//! Basic-block discovery for GenerateOopMap. Ported 1:1 from HotSpot
//! `generateOopMap.cpp` (`mark_bbheaders_and_count_gc_points`, `init_basic_blocks`,
//! `get_basic_block_containing`). A basic block begins at: the method entry, every
//! branch/switch/jsr target, every instruction immediately after a branch/return
//! (i.e. a non-fall-through boundary), the byte after a `jsr`, and every exception
//! handler PC. The abstract interpreter (later step) runs a fixpoint over these
//! blocks; each block carries the entry cell-state vector.

use super::bytecodes::{self, JSR, JSR_W};
use super::cell::CellTypeState;

/// `_stack_top` sentinels (HotSpot BasicBlock::Constants).
pub const DEAD_BASIC_BLOCK: i32 = -2;
pub const UNREACHED: i32 = -1;
/// `_monitor_top` of a state whose monitors aren't known (HotSpot `bad_monitors`).
pub const BAD_MONITORS: i32 = -1;

/// One basic block. `state` (entry vars+stack cell vector) is filled by the
/// dataflow pass; here we set the block boundaries only.
#[derive(Clone, Debug)]
pub struct BasicBlock {
    pub bci: usize,       // start of basic block
    pub end_bci: usize,   // bci of the LAST instruction in the block
    pub stack_top: i32,   // -1 bottom; -2 dead; >=0 reached (entry stack height)
    pub monitor_top: i32, // how many monitors are held, or BAD_MONITORS
    pub changed: bool,    // fixpoint flag
    /// Entry state: `max_locals + max_stack + max_monitors` cells (vars, stack, monitors). Empty until
    /// `init_state` allocates it in the dataflow step.
    pub state: Vec<CellTypeState>,
}

impl BasicBlock {
    fn new(bci: usize) -> Self {
        BasicBlock {
            bci,
            end_bci: bci,
            stack_top: DEAD_BASIC_BLOCK,
            monitor_top: BAD_MONITORS,
            changed: false,
            state: Vec::new(),
        }
    }
    pub fn is_reachable(&self) -> bool { self.stack_top >= 0 }
    pub fn is_dead(&self) -> bool { self.stack_top == DEAD_BASIC_BLOCK }
    pub fn is_alive(&self) -> bool { self.stack_top != DEAD_BASIC_BLOCK }
    pub fn mark_as_alive(&mut self) {
        debug_assert!(self.is_dead(), "must be dead");
        self.stack_top = UNREACHED;
    }
}

/// An exception-handler entry relevant to BB discovery: only the handler PC.
pub type HandlerPc = usize;

/// Compute the set of basic-block header bcis for `code`. 1:1 with
/// `mark_bbheaders_and_count_gc_points`:
/// - every exception handler pc is a header,
/// - the first instruction after a non-fall-through (or that IS a branch target),
/// - branch/switch/jsr targets,
/// - the instruction after a `jsr`/`jsr_w`.
pub fn mark_bb_headers(code: &[u8], handler_pcs: &[HandlerPc]) -> Vec<bool> {
    let mut hdr = vec![false; code.len()];
    let mark = |bci: usize, hdr: &mut Vec<bool>| {
        if bci < hdr.len() {
            hdr[bci] = true;
        }
    };

    // Exception handlers start basic blocks.
    for &pc in handler_pcs {
        mark(pc, &mut hdr);
    }

    let mut fell_through = false; // false → first instruction gets marked
    let mut bci = 0usize;
    while bci < code.len() {
        let len = bytecodes::instruction_length_at(code, bci);
        if len <= 0 { break; }
        let len = len as usize;

        if !fell_through {
            mark(bci, &mut hdr);
        }

        let flow = bytecodes::jump_targets(code, bci, len);
        for &t in &flow.targets {
            mark(t, &mut hdr);
        }
        fell_through = flow.fell_through;

        // Successor of a jsr is also a basic-block header.
        match bytecodes::java_code(code[bci]) {
            JSR | JSR_W => mark(bci + len, &mut hdr),
            _ => {}
        }

        bci += len;
    }
    hdr
}

/// Materialize basic blocks from the header bits + bytecode, setting each block's
/// `[bci, end_bci]`. 1:1 with `init_basic_blocks` (boundary computation only;
/// state vectors and monitor counting are set up in the dataflow step). Returns
/// the blocks sorted by `bci`.
pub fn build_basic_blocks(code: &[u8], handler_pcs: &[HandlerPc]) -> Vec<BasicBlock> {
    let hdr = mark_bb_headers(code, handler_pcs);
    let mut blocks: Vec<BasicBlock> = Vec::new();
    let mut prev_bci: isize = -1;

    let mut bci = 0usize;
    while bci < code.len() {
        let len = bytecodes::instruction_length_at(code, bci);
        if len <= 0 { break; }
        if hdr[bci] {
            if let Some(last) = blocks.last_mut() {
                last.end_bci = prev_bci as usize;
            }
            blocks.push(BasicBlock::new(bci));
        }
        prev_bci = bci as isize;
        bci += len as usize;
    }
    if let Some(last) = blocks.last_mut() {
        last.end_bci = prev_bci as usize;
    }
    blocks
}

/// Index of the basic block containing `bci` (the block whose `[bci, next.bci)`
/// range covers it). Binary search, 1:1 with `get_basic_block_containing`.
/// Returns None if no block contains it (shouldn't happen for valid bcis).
pub fn block_containing(blocks: &[BasicBlock], bci: usize) -> Option<usize> {
    if blocks.is_empty() { return None; }
    let (mut lo, mut hi) = (0isize, blocks.len() as isize - 1);
    while lo <= hi {
        let m = ((lo + hi) / 2) as usize;
        let mbci = blocks[m].bci;
        if m == blocks.len() - 1 {
            return if bci >= mbci { Some(m) } else { None };
        }
        let nbci = blocks[m + 1].bci;
        if mbci <= bci && bci < nbci {
            return Some(m);
        } else if mbci < bci {
            lo = m as isize + 1;
        } else {
            hi = m as isize - 1;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    // The same loop as bytecodes::tests::test_instruction_starts_tiles_exactly:
    //   0: iconst_0   1: istore_1   2: iload_1   3: bipush 10
    //   5: if_icmpge +9 (->14)   8: iinc   11: goto -9 (->2)   14: return
    fn loop_code() -> Vec<u8> {
        vec![3, 60, 27, 16, 10, 162, 0, 9, 132, 1, 1, 167, 0xFF, 0xF7, 177]
    }

    #[test]
    fn test_bb_headers_for_loop() {
        let code = loop_code();
        let hdr = mark_bb_headers(&code, &[]);
        // Headers (1:1 HotSpot): 0 (entry), 2 (goto target), 8 (fall-through of the
        // conditional if_icmpge@5 — a conditional branch ENDS its block, so its
        // successor is a header), 14 (if branch target).
        let headers: Vec<usize> = (0..hdr.len()).filter(|&i| hdr[i]).collect();
        assert_eq!(headers, vec![0, 2, 8, 14]);
    }

    #[test]
    fn test_build_blocks_for_loop() {
        let code = loop_code();
        let blocks = build_basic_blocks(&code, &[]);
        let ranges: Vec<(usize, usize)> = blocks.iter().map(|b| (b.bci, b.end_bci)).collect();
        // Starts 0,2,8,14:
        //  bb0: [0,1]   iconst_0, istore_1
        //  bb1: [2,5]   iload_1, bipush, if_icmpge (ends at the conditional branch)
        //  bb2: [8,11]  iinc, goto
        //  bb3: [14,14] return
        assert_eq!(ranges, vec![(0, 1), (2, 5), (8, 11), (14, 14)]);
        assert!(blocks.iter().all(|b| b.is_dead()));
    }

    #[test]
    fn test_block_containing() {
        let code = loop_code();
        let blocks = build_basic_blocks(&code, &[]);
        assert_eq!(block_containing(&blocks, 0), Some(0));
        assert_eq!(block_containing(&blocks, 1), Some(0));
        assert_eq!(block_containing(&blocks, 2), Some(1));
        assert_eq!(block_containing(&blocks, 5), Some(1));
        assert_eq!(block_containing(&blocks, 8), Some(2));
        assert_eq!(block_containing(&blocks, 11), Some(2));
        assert_eq!(block_containing(&blocks, 14), Some(3));
    }

    #[test]
    fn test_exception_handler_starts_block() {
        // Straight-line code, but a handler pc at 3 forces a block boundary there.
        //   0: aload_0(42)  1: iconst_0(3)  2: pop(87)  3: return(177)
        let code = vec![42, 3, 87, 177];
        let blocks = build_basic_blocks(&code, &[3]);
        let starts: Vec<usize> = blocks.iter().map(|b| b.bci).collect();
        assert_eq!(starts, vec![0, 3]);
    }

    #[test]
    fn test_mark_alive() {
        let code = loop_code();
        let mut blocks = build_basic_blocks(&code, &[]);
        assert!(blocks[0].is_dead());
        blocks[0].mark_as_alive();
        assert!(blocks[0].is_alive() && !blocks[0].is_reachable());
    }
}
