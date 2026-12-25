//! WebAssembly has blocks and loops instead of jumps. They come from the dominator tree, as in Ramsey,
//! "Beyond Relooper: Recursive Translation of Unstructured Control Flow to Structured
//! Control Flow": a block with several predecessors is behind the end of a WebAssembly
//! block around everything that goes to it, inside its dominator.

use crate::compiler::asm::wasm::{Function, Op};
use crate::compiler::Bailout;

/// What is open around the code that comes next.
#[derive(Copy, Clone, PartialEq)]
enum Around {
    Loop(usize),
    /// A WebAssembly block that this one is behind.
    Before(usize),
    If,
}

enum Step {
    /// A block with all that it dominates.
    Tree(usize),
    /// The same, without those behind it that others go to as well, but for these.
    Within(usize, Vec<usize>),
    /// An edge to a block.
    Branch(usize),
    Else,
    End,
}

/// The way through the blocks of a method.
pub(crate) struct Blocks {
    /// By block: those that it dominates immediately, in the order of the code.
    children: Vec<Vec<usize>>,
    is_loop_header: Vec<bool>,
    /// Whether more than one edge that doesn't go back comes to it, or one that can't have code for its
    /// target in between.
    is_behind: Vec<bool>,
    around: Vec<Around>,
    steps: Vec<Step>,
}

impl Blocks {
    /// `order`: reverse post-order, the entry first. `needs_labels`: whether the block ends with a jump
    /// that only goes to labels. Loops with more than one entry can't be written.
    pub(crate) fn new(order: &[usize], preds: &[Vec<usize>], children: Vec<Vec<usize>>, needs_labels: impl Fn(usize) -> bool) -> Result<Self, Bailout> {
        let mut number = vec![usize::MAX; preds.len()];
        for (i, &b) in order.iter().enumerate() { number[b] = i; }
        let mut depth = vec![0; preds.len()];
        let mut parent = vec![order[0]; preds.len()];
        for &b in order { for &c in &children[b] { (parent[c], depth[c]) = (b, depth[b] + 1); } }
        let dominates = |a: usize, mut b: usize| { while depth[b] > depth[a] { b = parent[b]; } a == b };
        let (mut is_loop_header, mut is_behind) = (vec![false; preds.len()], vec![false; preds.len()]);
        for &b in order {
            let (forward, back): (Vec<_>, Vec<_>) = preds[b].iter().partition(|&&p| number[p] < number[b]);
            if back.iter().any(|&p| !dominates(b, p)) { return Err("irreducible loop"); }
            is_loop_header[b] = !back.is_empty();
            is_behind[b] = forward.len() > 1 || forward.iter().any(|&p| needs_labels(p));
        }
        Ok(Blocks { children, is_loop_header, is_behind, around: vec![], steps: vec![Step::Tree(order[0])] })
    }

    /// How far out the label of a block is, if there is one.
    pub(crate) fn depth_of(&self, to: usize) -> Option<u32> {
        self.around.iter().rev().position(|&a| a == Around::Loop(to) || a == Around::Before(to)).map(|d| d as u32)
    }

    /// The block whose code comes next. At its end comes a jump or `goto` or `branch`, unless it leaves the method.
    pub(crate) fn next(&mut self, f: &mut Function) -> Option<usize> {
        while let Some(step) = self.steps.pop() {
            match step {
                Step::Tree(b) => {
                    if self.is_loop_header[b] {
                        f.loop_();
                        self.around.push(Around::Loop(b));
                        self.steps.push(Step::End);
                    }
                    let behind = self.children[b].iter().copied().filter(|&c| self.is_behind[c]).collect();
                    self.steps.push(Step::Within(b, behind));
                }
                Step::Within(b, mut behind) => match behind.pop() {
                    // The last one is the farthest.
                    Some(last) => {
                        f.block();
                        self.around.push(Around::Before(last));
                        self.steps.extend([Step::Tree(last), Step::End, Step::Within(b, behind)]);
                    }
                    None => return Some(b),
                },
                Step::Branch(to) => match self.depth_of(to) {
                    Some(depth) => f.br(depth),
                    None => self.steps.push(Step::Tree(to)),
                },
                Step::Else => f.op(Op::Else),
                Step::End => { f.op(Op::End); self.around.pop(); }
            }
        }
        None
    }

    pub(crate) fn goto(&mut self, to: usize) { self.steps.push(Step::Branch(to)); }

    /// To `then` if the condition on the stack holds. `is_likely`: whether it nearly always or never does.
    pub(crate) fn branch(&mut self, f: &mut Function, then: usize, otherwise: usize, is_likely: Option<bool>) {
        match (self.depth_of(then), self.depth_of(otherwise)) {
            (Some(depth), _) => { is_likely.inspect(|&l| f.hint(l)); f.br_if(depth); self.goto(otherwise); }
            (_, Some(depth)) => { f.op(Op::I32Eqz); is_likely.inspect(|&l| f.hint(!l)); f.br_if(depth); self.goto(then); }
            _ => {
                is_likely.inspect(|&l| f.hint(l));
                f.if_();
                self.around.push(Around::If);
                self.steps.extend([Step::End, Step::Branch(otherwise), Step::Else, Step::Branch(then)]);
            }
        }
    }
}
