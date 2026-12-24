use super::*;
use crate::runtime::math;

// ── BigInteger.implSquareToLen helpers ────────────────────────────────────
// 1:1 transliterations of the static helpers in
// src/java.base/share/classes/java/math/BigInteger.java that
// implSquareToLen calls (mulAdd, addOne, primitiveLeftShift). They mutate
// the int[] passed in and return the carry word.

#[inline]
fn mul_add_inplace(out: &mut [i32], r#in: &[i32], offset: usize, len: usize, k: i32) -> i32 {
    const LONG_MASK: u64 = 0xFFFFFFFF;
    let k_long = (k as u32 as u64) & LONG_MASK;
    let mut carry: u64 = 0;
    let mut offset_i = (out.len() as isize) - (offset as isize) - 1;
    let mut j = (len as isize) - 1;
    while j >= 0 {
        let in_v = (r#in[j as usize] as u32 as u64) & LONG_MASK;
        let out_v = (out[offset_i as usize] as u32 as u64) & LONG_MASK;
        let product = in_v.wrapping_mul(k_long).wrapping_add(out_v).wrapping_add(carry);
        out[offset_i as usize] = product as i32;
        carry = product >> 32;
        offset_i -= 1;
        j -= 1;
    }
    carry as i32
}

#[inline]
fn add_one_inplace(a: &mut [i32], offset: usize, mlen: usize, carry: i32) -> i32 {
    const LONG_MASK: u64 = 0xFFFFFFFF;
    let mut offset_i = (a.len() as isize) - 1 - (mlen as isize) - (offset as isize);
    let a_off = a[offset_i as usize] as u32 as u64;
    let t = (a_off & LONG_MASK).wrapping_add((carry as u32 as u64) & LONG_MASK);
    a[offset_i as usize] = t as i32;
    if (t >> 32) == 0 {
        return 0;
    }
    let mut mlen = mlen as isize;
    while {
        mlen -= 1;
        mlen >= 0
    } {
        offset_i -= 1;
        if offset_i < 0 {
            return 1;
        }
        let v = a[offset_i as usize].wrapping_add(1);
        a[offset_i as usize] = v;
        if v != 0 {
            return 0;
        }
    }
    1
}

#[inline]
fn primitive_left_shift(a: &mut [i32], len: usize, n: i32) {
    if len == 0 || n == 0 {
        return;
    }
    let shift_count_right = 32 - n;
    // shiftLeftImplWorker(a, a, 0, n, len-1)  (in-place)
    let num_iter = len - 1;
    let mut new_idx = 0usize;
    let mut old_idx = 0usize;
    while old_idx < num_iter {
        let v = ((a[old_idx] as u32) << n)
            | ((a[old_idx + 1] as u32) >> shift_count_right);
        a[new_idx] = v as i32;
        new_idx += 1;
        old_idx += 1;
    }
    let last = a[len - 1];
    a[len - 1] = last.wrapping_shl(n as u32);
}

impl JavaThread {
    /// Try to handle a static method call as a VM intrinsic.
    /// Returns Ok(Some(())) if handled, Ok(None) to fall through.
    #[inline(always)]
    /// The static intrinsic of (class, name, descriptor), as an id for
    /// call_static_intrinsic (HotSpot vmIntrinsics::ID, resolved once per
    /// Method at link time). 0 = not an intrinsic.
    pub(crate) fn static_intrinsic_id(class_name: &str, method_name: &str, method_type: &str) -> u16 {
        STATIC_INTRINSICS.iter()
            .find(|e| e.0 == class_name && e.1 == method_name && e.2 == method_type)
            .map(|e| ((e.3 as u16) << 8) | e.4 as u16)
            .unwrap_or(0)
    }

    /// Run the static intrinsic `id` (static_intrinsic_id). `Ok(None)`: the
    /// intrinsic declined these arguments; the call proceeds normally.
    pub(crate) fn call_static_intrinsic(&mut self, id: u16) -> Result<Option<()>> {
        let arm = id as u8;
        match (id >> 8) as u8 {
            1 => self.intrinsic_big_integer(arm),
            2 => self.intrinsic_math(arm),
            3 => self.intrinsic_integer(arm),
            4 => self.intrinsic_long(arm),
            5 => self.intrinsic_float(arm),
            6 => self.intrinsic_double(arm),
            7 => self.intrinsic_objects(arm),
            8 => self.intrinsic_arrays_support(arm),
            9 => self.intrinsic_thread(arm),
            _ => Ok(None),
        }
    }

    /// Link-time lookup plus call (first execution of a call site).
    pub(crate) fn try_static_intrinsic(
        &mut self,
        class_name: &str,
        method_name: &str,
        method_type: &str,
    ) -> Result<Option<()>> {
        match Self::static_intrinsic_id(class_name, method_name, method_type) {
            0 => Ok(None),
            id => self.call_static_intrinsic(id),
        }
    }

    /// HotSpot @IntrinsicCandidate methods for BigInteger.
    /// Without these, RSA/Diffie-Hellman/elliptic-curve setup is unusable in
    /// our pure interpreter (Mojang's "Generating keypair" alone can take many
    /// minutes interpreted vs. tens of milliseconds with HotSpot intrinsics).
    /// 1:1 transliterations of the Java source — no algorithmic shortcuts —
    /// matching the bit-exact semantics HotSpot guarantees.
    fn intrinsic_big_integer(&mut self, arm: u8) -> Result<Option<()>> {
        const LONG_MASK: u64 = 0xFFFFFFFF;
        match arm {
            // private static int implMulAdd(int[] out, int[] in, int offset, int len, int k)
            0 => {
                let k = self.pop_stack()?.as_int();
                let len = self.pop_stack()?.as_int();
                let mut offset = self.pop_stack()?.as_int();
                let in_ref = self.pop_stack()?.as_ref();
                let out_ref = self.pop_stack()?.as_ref();
                let k_long = (k as u32 as u64) & LONG_MASK;
                let mut carry: u64 = 0;
                let in_arr = vm!(self, heap).get_array_view(in_ref)?;
                let in_len = in_arr.len();
                let in_ptr = in_arr.ints().as_ptr();
                let mut out_arr = vm!(self, heap).get_array_view(out_ref)?;
                let out_len = out_arr.len();
                let out_slice = out_arr.ints_mut();
                offset = (out_len as i32) - offset - 1;
                let mut j = (len as isize) - 1;
                while j >= 0 {
                    let in_val = unsafe { *in_ptr.add(j as usize) } as u32 as u64;
                    let out_val = out_slice[offset as usize] as u32 as u64;
                    let product = in_val.wrapping_mul(k_long)
                        .wrapping_add(out_val & LONG_MASK)
                        .wrapping_add(carry);
                    out_slice[offset as usize] = product as i32;
                    carry = product >> 32;
                    offset -= 1;
                    j -= 1;
                }
                let _ = in_len;
                self.push_stack(types::Slot::int(carry as i32))?;
                Ok(Some(()))
            }
            // private static int[] implMultiplyToLen(int[] x, int xlen, int[] y, int ylen, int[] z)
            1 => {
                let z_ref = self.pop_stack()?.as_ref();
                let ylen = self.pop_stack()?.as_int();
                let y_ref = self.pop_stack()?.as_ref();
                let xlen = self.pop_stack()?.as_int();
                let x_ref = self.pop_stack()?.as_ref();
                let xstart = (xlen - 1) as isize;
                let ystart = (ylen - 1) as isize;
                // Snapshot x and y (read-only) into a local Vec to drop borrow on heap.
                let x_arr = vm!(self, heap).get_array_view(x_ref)?;
                let x_vec: Vec<i32> = (0..(xstart + 1) as usize)
                    .map(|i| x_arr.ints()[i])
                    .collect();
                let y_arr = vm!(self, heap).get_array_view(y_ref)?;
                let y_vec: Vec<i32> = (0..(ystart + 1) as usize)
                    .map(|i| y_arr.ints()[i])
                    .collect();
                let mut z_arr = vm!(self, heap).get_array_view(z_ref)?;
                let z_slice = z_arr.ints_mut();
                let mut carry: u64 = 0;
                let mut k = ystart + 1 + xstart;
                let x_xstart = (x_vec[xstart as usize] as u32 as u64) & LONG_MASK;
                let mut j = ystart;
                while j >= 0 {
                    let yj = (y_vec[j as usize] as u32 as u64) & LONG_MASK;
                    let product = yj.wrapping_mul(x_xstart).wrapping_add(carry);
                    z_slice[k as usize] = product as i32;
                    carry = product >> 32;
                    j -= 1;
                    k -= 1;
                }
                z_slice[xstart as usize] = carry as i32;

                let mut i = xstart - 1;
                while i >= 0 {
                    carry = 0;
                    let xi = (x_vec[i as usize] as u32 as u64) & LONG_MASK;
                    let mut k = ystart + 1 + i;
                    let mut j = ystart;
                    while j >= 0 {
                        let yj = (y_vec[j as usize] as u32 as u64) & LONG_MASK;
                        let zk = (z_slice[k as usize] as u32 as u64) & LONG_MASK;
                        let product = yj.wrapping_mul(xi)
                            .wrapping_add(zk)
                            .wrapping_add(carry);
                        z_slice[k as usize] = product as i32;
                        carry = product >> 32;
                        j -= 1;
                        k -= 1;
                    }
                    z_slice[i as usize] = carry as i32;
                    i -= 1;
                }
                self.push_stack(types::Slot::obj_ref(z_ref))?;
                Ok(Some(()))
            }
            // private static int[] implSquareToLen(int[] x, int len, int[] z, int zlen)
            2 => {
                let zlen = self.pop_stack()?.as_int() as usize;
                let z_ref = self.pop_stack()?.as_ref();
                let len = self.pop_stack()?.as_int() as usize;
                let x_ref = self.pop_stack()?.as_ref();
                // Snapshot x.
                let x_arr = vm!(self, heap).get_array_view(x_ref)?;
                let x_vec: Vec<i32> = (0..len).map(|i| x_arr.ints()[i]).collect();
                let mut z_arr = vm!(self, heap).get_array_view(z_ref)?;
                let z_slice = z_arr.ints_mut();

                // Store the squares, right-shifted one bit (i.e., divided by 2)
                let mut last_product_low_word: u32 = 0;
                let mut i = 0usize;
                for &x in &x_vec[..len] {
                    let piece = (x as u32 as u64) & LONG_MASK;
                    let product = piece.wrapping_mul(piece);
                    z_slice[i] =
                        ((last_product_low_word << 31) | ((product >> 33) as u32)) as i32;
                    i += 1;
                    z_slice[i] = (product >> 1) as u32 as i32;
                    i += 1;
                    last_product_low_word = product as u32;
                }

                // Add in off-diagonal sums via mulAdd + addOne (both operate on z).
                let mut offset: usize = 1;
                let mut i = len;
                while i > 0 {
                    let t = x_vec[i - 1];
                    // mulAdd(z, x_vec, offset, i-1, t) — mutates z
                    let t_carry = mul_add_inplace(z_slice, &x_vec, offset, i - 1, t);
                    // addOne(z, offset-1, i, t_carry) — mutates z
                    add_one_inplace(z_slice, offset - 1, i, t_carry);
                    i -= 1;
                    offset += 2;
                }

                // Shift back up by 1, set low bit
                primitive_left_shift(z_slice, zlen, 1);
                let last = z_slice[zlen - 1];
                z_slice[zlen - 1] = last | (x_vec[len - 1] & 1);

                self.push_stack(types::Slot::obj_ref(z_ref))?;
                Ok(Some(()))
            }
            // private static void shiftLeftImplWorker(int[] newArr, int[] oldArr, int newIdx, int shiftCount, int numIter)
            3 => {
                let num_iter = self.pop_stack()?.as_int() as usize;
                let shift_count = self.pop_stack()?.as_int();
                let mut new_idx = self.pop_stack()?.as_int() as usize;
                let old_ref = self.pop_stack()?.as_ref();
                let new_ref = self.pop_stack()?.as_ref();
                let old_arr = vm!(self, heap).get_array_view(old_ref)?;
                let old_vec: Vec<i32> = (0..=num_iter)
                    .map(|i| old_arr.ints()[i])
                    .collect();
                let mut new_arr = vm!(self, heap).get_array_view(new_ref)?;
                let new_slice = new_arr.ints_mut();
                let shift_count_right = 32 - shift_count;
                let mut old_idx = 0usize;
                while old_idx < num_iter {
                    let v = ((old_vec[old_idx] as u32) << shift_count)
                        | ((old_vec[old_idx + 1] as u32) >> shift_count_right);
                    new_slice[new_idx] = v as i32;
                    new_idx += 1;
                    old_idx += 1;
                }
                Ok(Some(()))
            }
            _ => Ok(None),
        }
    }

    /// Pop one double, apply `f`, push the double result. Shared body for the
    /// unary (D)D Math transcendental intrinsics.
    #[inline]
    fn math_unary_d(&mut self, f: impl Fn(f64) -> f64) -> Result<Option<()>> {
        let v = self.pop_stack_cat2()?.as_double();
        self.push_stack_cat2(types::Slot::double(f(v)))?;
        Ok(Some(()))
    }

    // Without the closures it doesn't compile: these are functions with C's calling convention.
    #[allow(clippy::redundant_closure)]
    fn intrinsic_math(&mut self, arm: u8) -> Result<Option<()>> {
        // Transcendental (D)D / (DD)D intrinsics — HotSpot's _dsin/_dcos/_dtan/
        // _dlog/_dlog10/_dexp/_dpow/_dsqrt set on java/lang/Math (vmIntrinsics.hpp).
        // Only for Math, NOT StrictMath: StrictMath requires the bit-exact fdlibm
        // result (its Java body is the fdlibm port), whereas Math permits a 1-2
        // ULP platform implementation — exactly what HotSpot does (intrinsify
        // Math.* to hardware/libm, leave StrictMath.* on the Java path). Rust's
        // libm-backed f64 methods match Math's accuracy contract; routing
        // StrictMath through them would risk a last-ULP divergence, so we don't.
        // Arms 0.. of this block are java/lang/Math only (see STATIC_INTRINSICS).
        {
            match arm {
                0 => return self.math_unary_d(|x| math::sin(x)),
                1 => return self.math_unary_d(|x| math::cos(x)),
                2 => return self.math_unary_d(|x| math::tan(x)),
                3 => return self.math_unary_d(|x| x.asin()),
                4 => return self.math_unary_d(|x| x.acos()),
                5 => return self.math_unary_d(|x| x.atan()),
                6 => return self.math_unary_d(|x| x.sinh()),
                7 => return self.math_unary_d(|x| x.cosh()),
                8 => return self.math_unary_d(|x| x.tanh()),
                9 => return self.math_unary_d(|x| math::exp(x)),
                10 => return self.math_unary_d(|x| math::log(x)),
                11 => return self.math_unary_d(|x| math::log10(x)),
                12 => return self.math_unary_d(|x| x.cbrt()),
                13 => return self.math_unary_d(|x| x.exp_m1()),
                14 => return self.math_unary_d(|x| x.ln_1p()),
                15 => return self.math_unary_d(|x| x.to_radians()),
                16 => return self.math_unary_d(|x| x.to_degrees()),
                17 => {
                    let b = self.pop_stack_cat2()?.as_double();
                    let a = self.pop_stack_cat2()?.as_double();
                    self.push_stack_cat2(types::Slot::double(math::pow(a, b)))?;
                    return Ok(Some(()));
                }
                18 => {
                    let x = self.pop_stack_cat2()?.as_double();
                    let y = self.pop_stack_cat2()?.as_double();
                    self.push_stack_cat2(types::Slot::double(y.atan2(x)))?;
                    return Ok(Some(()));
                }
                19 => {
                    let y = self.pop_stack_cat2()?.as_double();
                    let x = self.pop_stack_cat2()?.as_double();
                    self.push_stack_cat2(types::Slot::double(x.hypot(y)))?;
                    return Ok(Some(()));
                }
                _ => {}
            }
        }
        match arm {
            20 => {
                let b = self.pop_stack()?.as_int();
                let a = self.pop_stack()?.as_int();
                self.push_stack(types::Slot::int(a.max(b)))?;
                Ok(Some(()))
            }
            21 => {
                let b = self.pop_stack()?.as_int();
                let a = self.pop_stack()?.as_int();
                self.push_stack(types::Slot::int(a.min(b)))?;
                Ok(Some(()))
            }
            22 => {
                let b = self.pop_stack_cat2()?.as_long();
                let a = self.pop_stack_cat2()?.as_long();
                self.push_stack_cat2(types::Slot::long(a.max(b)))?;
                Ok(Some(()))
            }
            23 => {
                let b = self.pop_stack_cat2()?.as_long();
                let a = self.pop_stack_cat2()?.as_long();
                self.push_stack_cat2(types::Slot::long(a.min(b)))?;
                Ok(Some(()))
            }
            24 => {
                let v = self.pop_stack()?.as_int();
                self.push_stack(types::Slot::int(v.wrapping_abs()))?;
                Ok(Some(()))
            }
            25 => {
                let v = self.pop_stack_cat2()?.as_long();
                self.push_stack_cat2(types::Slot::long(v.wrapping_abs()))?;
                Ok(Some(()))
            }
            26 => {
                let v = self.pop_stack()?.as_float();
                self.push_stack(types::Slot::float(v.abs()))?;
                Ok(Some(()))
            }
            27 => {
                let v = self.pop_stack_cat2()?.as_double();
                self.push_stack_cat2(types::Slot::double(v.abs()))?;
                Ok(Some(()))
            }
            28 => {
                let v = self.pop_stack_cat2()?.as_double();
                self.push_stack_cat2(types::Slot::double(v.sqrt()))?;
                Ok(Some(()))
            }
            29 => {
                let v = self.pop_stack_cat2()?.as_double();
                self.push_stack_cat2(types::Slot::double(v.ceil()))?;
                Ok(Some(()))
            }
            30 => {
                let v = self.pop_stack_cat2()?.as_double();
                self.push_stack_cat2(types::Slot::double(v.floor()))?;
                Ok(Some(()))
            }
            31 => {
                // Java Math.round rounds half toward +infinity (floor(a+0.5)), NOT
                // half-away-from-zero like Rust's f32::round — round(-2.5) is -2,
                // not -3. Transliterate the exact JDK 23 bit algorithm (FloatConsts:
                // SIGNIFICAND_WIDTH=24, EXP_BIAS=127, EXP_BIT_MASK=0x7F80_0000,
                // SIGNIF_BIT_MASK=0x007F_FFFF) so every tie and the
                // 0.4999999f-round-up case match HotSpot's intrinsic exactly.
                let v = self.pop_stack()?.as_float();
                let int_bits = v.to_bits() as i32;
                let biased_exp = (int_bits & 0x7F80_0000u32 as i32) >> (24 - 1);
                let shift = (24 - 2 + 127) - biased_exp;
                let r_val = if (shift & -32) == 0 {
                    let mut r = (int_bits & 0x007F_FFFF) | (0x007F_FFFF + 1);
                    if int_bits < 0 { r = -r; }
                    ((r >> shift) + 1) >> 1
                } else {
                    v as i32 // saturating f2i, matches Java (int) narrowing
                };
                self.push_stack(types::Slot::int(r_val))?;
                Ok(Some(()))
            }
            32 => {
                // See round(F)I — half-toward-+infinity. JDK 23 bit algorithm
                // (DoubleConsts: SIGNIFICAND_WIDTH=53, EXP_BIAS=1023,
                // EXP_BIT_MASK=0x7FF0_..._0000, SIGNIF_BIT_MASK=0x000F_FFFF_FFFF_FFFF).
                let v = self.pop_stack_cat2()?.as_double();
                let long_bits = v.to_bits() as i64;
                let biased_exp = (long_bits & 0x7FF0_0000_0000_0000u64 as i64) >> (53 - 1);
                let shift = (53 - 2 + 1023) - biased_exp;
                let r_val = if (shift & -64) == 0 {
                    let mut r = (long_bits & 0x000F_FFFF_FFFF_FFFFi64) | (0x000F_FFFF_FFFF_FFFFi64 + 1);
                    if long_bits < 0 { r = -r; }
                    ((r >> shift) + 1) >> 1
                } else {
                    v as i64 // saturating d2l, matches Java (long) narrowing
                };
                self.push_stack_cat2(types::Slot::long(r_val))?;
                Ok(Some(()))
            }
            33 => {
                let b = self.pop_stack()?.as_int();
                let a = self.pop_stack()?.as_int();
                match a.checked_add(b) {
                    Some(r) => { self.push_stack(types::Slot::int(r))?; Ok(Some(())) }
                    None => Err(eyre!(self.alloc_exception("java/lang/ArithmeticException"))),
                }
            }
            34 => {
                let b = self.pop_stack_cat2()?.as_long();
                let a = self.pop_stack_cat2()?.as_long();
                match a.checked_add(b) {
                    Some(r) => { self.push_stack_cat2(types::Slot::long(r))?; Ok(Some(())) }
                    None => Err(eyre!(self.alloc_exception("java/lang/ArithmeticException"))),
                }
            }
            35 => {
                let b = self.pop_stack()?.as_int();
                let a = self.pop_stack()?.as_int();
                match a.checked_mul(b) {
                    Some(r) => { self.push_stack(types::Slot::int(r))?; Ok(Some(())) }
                    None => Err(eyre!(self.alloc_exception("java/lang/ArithmeticException"))),
                }
            }
            36 => {
                let b = self.pop_stack()?.as_int();
                let a = self.pop_stack()?.as_int();
                match a.checked_sub(b) {
                    Some(r) => { self.push_stack(types::Slot::int(r))?; Ok(Some(())) }
                    None => Err(eyre!(self.alloc_exception("java/lang/ArithmeticException"))),
                }
            }
            37 => {
                let b = self.pop_stack()?.as_int();
                let a = self.pop_stack()?.as_int();
                if b == 0 {
                    return Err(eyre!(self.alloc_exception("java/lang/ArithmeticException")));
                }
                self.push_stack(types::Slot::int(a.rem_euclid(b)))?;
                Ok(Some(()))
            }
            38 => {
                let b = self.pop_stack()?.as_int();
                let a = self.pop_stack()?.as_int();
                if b == 0 {
                    return Err(eyre!(self.alloc_exception("java/lang/ArithmeticException")));
                }
                self.push_stack(types::Slot::int(a.div_euclid(b)))?;
                Ok(Some(()))
            }
            _ => Ok(None),
        }
    }

    fn intrinsic_integer(&mut self, arm: u8) -> Result<Option<()>> {
        match arm {
            // public static String toString(int i) — @IntrinsicCandidate
            // Bench shows ~25× gap on `"key"+i` concat; this method is
            // hammered by every concat. Equivalent to building the latin1
            // byte[] inline and wrapping in new String(buf, LATIN1) — which
            // in our impl is just `alloc_string(&format!("{}", i))`. The
            // alloc_string intern cache absorbs repeated values too.
            0 => {
                let v = self.pop_stack()?.as_int();
                let s = v.to_string();
                // Allocate a FRESH String (no intern). HotSpot's intrinsic
                // creates a new latin1 byte[] and wraps it in `new String(buf,
                // LATIN1)` — distinct object every call. Going through
                // alloc_string (which interns via self.strings) would mean
                // `Integer.toString(42) == Integer.toString(42)` returns true
                // in our impl but false in HotSpot — a behavioral divergence.
                let str_arr_ref = vm!(self, heap).alloc_byte_array(s.as_bytes());
                let str_ref = vm!(self, heap)
                    .alloc_obj(vm_mut!(self, class_loader), "java/lang/String")?;
                let str_obj = vm!(self, heap).get_obj_view(str_ref)?;
                str_obj.new_field("value", types::Slot::obj_ref(str_arr_ref))?;
                str_obj.new_field("coder", types::Slot::int(0))?; // LATIN1
                self.push_stack(types::Slot::obj_ref(str_ref))?;
                Ok(Some(()))
            }
            2 => {
                let v = self.pop_stack()?.as_int() as u32;
                self.push_stack(types::Slot::int(v.leading_zeros() as i32))?;
                Ok(Some(()))
            }
            3 => {
                let v = self.pop_stack()?.as_int() as u32;
                self.push_stack(types::Slot::int(v.trailing_zeros() as i32))?;
                Ok(Some(()))
            }
            4 => {
                let v = self.pop_stack()?.as_int() as u32;
                self.push_stack(types::Slot::int(v.count_ones() as i32))?;
                Ok(Some(()))
            }
            5 => {
                let v = self.pop_stack()?.as_int() as u32;
                self.push_stack(types::Slot::int(v.reverse_bits() as i32))?;
                Ok(Some(()))
            }
            6 => {
                let v = self.pop_stack()?.as_int();
                self.push_stack(types::Slot::int(v.swap_bytes()))?;
                Ok(Some(()))
            }
            7 => {
                let b = self.pop_stack()?.as_int() as u32;
                let a = self.pop_stack()?.as_int() as u32;
                let r = if a < b { -1 } else if a > b { 1 } else { 0 };
                self.push_stack(types::Slot::int(r))?;
                Ok(Some(()))
            }
            8 => {
                let b = self.pop_stack()?.as_int() as u32;
                let a = self.pop_stack()?.as_int() as u32;
                if b == 0 {
                    return Err(eyre!(self.alloc_exception("java/lang/ArithmeticException")));
                }
                self.push_stack(types::Slot::int((a / b) as i32))?;
                Ok(Some(()))
            }
            9 => {
                let b = self.pop_stack()?.as_int() as u32;
                let a = self.pop_stack()?.as_int() as u32;
                if b == 0 {
                    return Err(eyre!(self.alloc_exception("java/lang/ArithmeticException")));
                }
                self.push_stack(types::Slot::int((a % b) as i32))?;
                Ok(Some(()))
            }
            _ => Ok(None),
        }
    }

    fn intrinsic_long(&mut self, arm: u8) -> Result<Option<()>> {
        match arm {
            0 => {
                let v = self.pop_stack_cat2()?.as_long() as u64;
                self.push_stack(types::Slot::int(v.leading_zeros() as i32))?;
                Ok(Some(()))
            }
            1 => {
                let v = self.pop_stack_cat2()?.as_long() as u64;
                self.push_stack(types::Slot::int(v.trailing_zeros() as i32))?;
                Ok(Some(()))
            }
            2 => {
                let v = self.pop_stack_cat2()?.as_long() as u64;
                self.push_stack(types::Slot::int(v.count_ones() as i32))?;
                Ok(Some(()))
            }
            3 => {
                let v = self.pop_stack_cat2()?.as_long() as u64;
                self.push_stack_cat2(types::Slot::long(v.reverse_bits() as i64))?;
                Ok(Some(()))
            }
            4 => {
                let v = self.pop_stack_cat2()?.as_long();
                self.push_stack_cat2(types::Slot::long(v.swap_bytes()))?;
                Ok(Some(()))
            }
            5 => {
                let b = self.pop_stack_cat2()?.as_long() as u64;
                let a = self.pop_stack_cat2()?.as_long() as u64;
                let r = if a < b { -1 } else if a > b { 1 } else { 0 };
                self.push_stack(types::Slot::int(r))?;
                Ok(Some(()))
            }
            _ => Ok(None),
        }
    }

    fn intrinsic_float(&mut self, arm: u8) -> Result<Option<()>> {
        match arm {
            0 => {
                let v = self.pop_stack()?.as_float();
                self.push_stack(types::Slot::int(v.to_bits() as i32))?;
                Ok(Some(()))
            }
            1 => {
                let v = self.pop_stack()?.as_int();
                self.push_stack(types::Slot::float(f32::from_bits(v as u32)))?;
                Ok(Some(()))
            }
            _ => Ok(None),
        }
    }

    fn intrinsic_double(&mut self, arm: u8) -> Result<Option<()>> {
        match arm {
            0 => {
                let v = self.pop_stack_cat2()?.as_double();
                self.push_stack_cat2(types::Slot::long(v.to_bits() as i64))?;
                Ok(Some(()))
            }
            1 => {
                let v = self.pop_stack_cat2()?.as_long();
                self.push_stack_cat2(types::Slot::double(f64::from_bits(v as u64)))?;
                Ok(Some(()))
            }
            _ => Ok(None),
        }
    }

    fn intrinsic_objects(&mut self, arm: u8) -> Result<Option<()>> {
        match arm {
            0 => {
                let obj = self.pop_stack()?;
                if obj.is_null() {
                    return Err(eyre!(self.alloc_exception("java/lang/NullPointerException")));
                }
                self.push_stack(obj)?;
                Ok(Some(()))
            }
            1 => {
                let length = self.pop_stack()?.as_int();
                let index = self.pop_stack()?.as_int();
                if index < 0 || index >= length {
                    return Err(eyre!(self.alloc_exception_msg("java/lang/ArrayIndexOutOfBoundsException", &format!("Index {} out of bounds for length {}", index as u32 as usize, length as u32 as usize))));
                }
                self.push_stack(types::Slot::int(index))?;
                Ok(Some(()))
            }
            _ => Ok(None),
        }
    }

    /// Thread.currentThread (HotSpot MethodKind java_lang_Thread_currentThread,
    /// TemplateInterpreterGenerator::generate_currentThread): the current
    /// thread's oop.
    fn intrinsic_thread(&mut self, arm: u8) -> Result<Option<()>> {
        match arm {
            0 => {
                let t = self.get_current_thread_obj();
                self.push_stack(t)?;
                Ok(Some(()))
            }
            _ => Ok(None),
        }
    }

    /// ArraysSupport.vectorizedHashCode. `basic_type` says how to read the
    /// elements: T_BOOLEAN is unsigned bytes, and T_CHAR over a byte[] is UTF-16
    /// (fromIndex and length then count chars).
    fn vectorized_hash_code(&mut self, arr_ref: ju4, from: i32, length: i32, initial: i32, basic_type: i32) -> Result<i32> {
        const T_BOOLEAN: i32 = 4;
        const T_CHAR: i32 = 5;
        if arr_ref == 0 { return Ok(initial); }
        let array = vm!(self, heap).get_array_view(arr_ref)?;
        let (from, to) = (from as usize, (from + length) as usize);
        let step = |h: i32, v: i32| h.wrapping_mul(31).wrapping_add(v);
        let is_bytes = array.elem_type() == types::ElemType::Byte;
        Ok(match basic_type {
            T_BOOLEAN => array.bytes()[from..to].iter().fold(initial, |h, &b| step(h, b as i32)),
            T_CHAR if is_bytes => array.bytes()[2 * from..2 * to].chunks_exact(2)
                .fold(initial, |h, c| step(h, u16::from_ne_bytes([c[0], c[1]]) as i32)),
            _ => {
                if to > array.len() {
                    return Err(eyre!("vectorizedHashCode: range {}..{} exceeds {}", from, to, array));
                }
                array.iter().skip(from).take(to - from).fold(initial, |h, v| step(h, v.as_int()))
            }
        })
    }

    fn intrinsic_arrays_support(&mut self, arm: u8) -> Result<Option<()>> {
        match arm {
            // vectorizedHashCode(Object a, int fromIndex, int length, int initialValue, int basicType)
            0 => {
                let basic_type = self.pop_stack()?.as_int();
                let initial = self.pop_stack()?.as_int();
                let length = self.pop_stack()?.as_int();
                let from_index = self.pop_stack()?.as_int();
                let arr_ref = self.pop_stack()?.as_ref();
                let h = self.vectorized_hash_code(arr_ref, from_index, length, initial, basic_type)?;
                self.push_stack(types::Slot::int(h))?;
                Ok(Some(()))
            }
            // hashCodeOfUnsigned(byte[] a, int fromIndex, int length, int initialValue)
            1 => {
                const T_BOOLEAN: i32 = 4;
                let initial = self.pop_stack()?.as_int();
                let length = self.pop_stack()?.as_int();
                let from_index = self.pop_stack()?.as_int();
                let arr_ref = self.pop_stack()?.as_ref();
                let h = self.vectorized_hash_code(arr_ref, from_index, length, initial, T_BOOLEAN)?;
                self.push_stack(types::Slot::int(h))?;
                Ok(Some(()))
            }
            _ => Ok(None),
        }
    }

    // NOTE: Preconditions.checkIndex(II, BiFunction) is deliberately NOT
    // intrinsified. The BiFunction is the out-of-bounds *exception
    // formatter* — String passes SIOOBE_FORMATTER to get a
    // StringIndexOutOfBoundsException, others pass IOOBE_FORMATTER. A
    // shortcut that ignores it and throws a hardcoded
    // ArrayIndexOutOfBoundsException breaks the exception-type contract
    // (e.g. String.charAt(len) must throw StringIndexOutOfBoundsException,
    // which Mauve java/lang/String/charAt verifies). Let the real
    // bytecode run — it invokes the formatter via outOfBoundsCheckIndex.

    /// Virtual intrinsics — disabled to match HotSpot (no interpreter shortcuts).
    #[inline(always)]
    /// Link-time test of whether the selected method (declaring class, name,
    /// descriptor) may be handled by `virtual_ic_dispatch`'s intrinsic checks
    /// (`try_virtual_intrinsic`).
    pub(crate) fn virtual_intrinsic_candidate(class_name: &str, method_name: &str, method_type: &str) -> bool {
        class_name == "jdk/internal/misc/Unsafe" && Self::subword_cas(method_name, method_type).is_some()
    }

    pub(crate) fn try_virtual_intrinsic(
        &mut self,
        class_name: &str,
        method_name: &str,
        method_type: &str,
    ) -> Result<Option<()>> {
        // Unsafe sub-word CAS/xchg: @IntrinsicCandidate on HotSpot, which compiles
        // them to a TRUE 1-/2-byte atomic op at the real field offset. Their Java
        // *bodies* (jdk.internal.misc.Unsafe.compareAndExchangeByte/Short) are
        // word-tearing FALLBACKS that mask the offset to a 4-byte boundary
        // (offset & ~3) and splice the sub-word into an int lane read via
        // getIntVolatile. On our word-per-slot heap that fallback is catastrophically
        // wrong: two adjacent sub-word fields (e.g. two booleans a@12, b@13) both
        // mask to offset 12 and CAS the SAME slot, so concurrent CASes on distinct
        // fields clobber each other. Any AtomicBoolean / byte|short|char VarHandle
        // CAS routed through Unsafe.compareAndSetByte/Short hits this. We intrinsify
        // like HotSpot: operate on the real field at the real offset, under cas_lock.
        // (NOTE: the jcstress BasicJMM_03 ByteCAS test does NOT hit this path — its
        // boolean VarHandle CAS goes through the NATIVE VarHandleBooleans
        // FieldInstanceReadWrite handler, which already uses the real offset. This
        // fix is for the Unsafe-mediated sub-word CAS the JDK's own byte/short
        // VarHandles and AtomicIntegerFieldUpdater-style paths use.)
        if class_name == "jdk/internal/misc/Unsafe" {
            if let Some(handled) = self.try_unsafe_subword_cas_intrinsic(method_name, method_type)? {
                return Ok(Some(handled));
            }
        }
        let _ = (method_name, method_type);
        Ok(None)
    }

    /// Whether it returns the old value, and the mask of the value's bits.
    fn subword_cas(method_name: &str, method_type: &str) -> Option<(bool, u32)> {
        match (method_name, method_type) {
            ("compareAndSetByte", "(Ljava/lang/Object;JBB)Z") => Some((false, 0xFFu32)),
            ("compareAndExchangeByte", "(Ljava/lang/Object;JBB)B")
            | ("compareAndExchangeByteAcquire", "(Ljava/lang/Object;JBB)B")
            | ("compareAndExchangeByteRelease", "(Ljava/lang/Object;JBB)B")
            | ("weakCompareAndSetByte", "(Ljava/lang/Object;JBB)Z")
            | ("weakCompareAndSetBytePlain", "(Ljava/lang/Object;JBB)Z")
            | ("weakCompareAndSetByteAcquire", "(Ljava/lang/Object;JBB)Z")
            | ("weakCompareAndSetByteRelease", "(Ljava/lang/Object;JBB)Z") => {
                Some((method_name.contains("Exchange"), 0xFFu32))
            }
            ("compareAndSetShort", "(Ljava/lang/Object;JSS)Z") => Some((false, 0xFFFFu32)),
            ("compareAndExchangeShort", "(Ljava/lang/Object;JSS)S")
            | ("compareAndExchangeShortAcquire", "(Ljava/lang/Object;JSS)S")
            | ("compareAndExchangeShortRelease", "(Ljava/lang/Object;JSS)S")
            | ("weakCompareAndSetShort", "(Ljava/lang/Object;JSS)Z")
            | ("weakCompareAndSetShortPlain", "(Ljava/lang/Object;JSS)Z")
            | ("weakCompareAndSetShortAcquire", "(Ljava/lang/Object;JSS)Z")
            | ("weakCompareAndSetShortRelease", "(Ljava/lang/Object;JSS)Z") => {
                Some((method_name.contains("Exchange"), 0xFFFFu32))
            }
            _ => None,
        }
    }

    /// Sub-word (byte/short) CAS/compareAndExchange/getAndSet intrinsics that
    /// bypass the word-tearing Java fallback. Operate on the real field via the
    /// same (obj, offset) resolution the native int-CAS uses, under cas_lock.
    /// boolean CAS routes through compareAndSetByte, and char through short, so
    /// covering byte + short covers every sub-word VarHandle CAS.
    fn try_unsafe_subword_cas_intrinsic(
        &mut self,
        method_name: &str,
        method_type: &str,
    ) -> Result<Option<()>> {
        // Signatures (receiver = Unsafe, not in descriptor):
        //   compareAndSetByte      (Ljava/lang/Object;JBB)Z
        //   compareAndExchangeByte (Ljava/lang/Object;JBB)B  (+Acquire/Release)
        //   compareAndSetShort     (Ljava/lang/Object;JSS)Z
        //   compareAndExchangeShort(Ljava/lang/Object;JSS)S  (+Acquire/Release)
        let Some((is_exchange, mask)) = Self::subword_cas(method_name, method_type) else { return Ok(None) };

        // Stack: [receiver(Unsafe), obj, offsetHi, offsetLo, expected, new]
        // long occupies 2 slots. Total = 1 receiver + 1 obj + 2 long + 1 exp + 1 new = 6.
        let frame = self.frames.last().unwrap();
        let total = 6;
        if frame.stack_top < frame.stack_start + total {
            return Ok(None);
        }
        let base = frame.stack_top - total;
        let buf = self.arena.buf();
        let obj = buf[base + 1];
        let offset = buf[base + 2].as_long(); // cat-2 low slot holds the full long
        let expected = buf[base + 4].as_int();
        let new_val = buf[base + 5].as_int();

        // NPE on null receiver-object matches Objects.requireNonNull in the Java body.
        if obj.is_null() {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0);
            let frame = self.frames.last_mut().unwrap();
            frame.stack_top -= total;
            return Ok(Some(()));
        }

        let target = self.resolve_unsafe_target(obj, offset)?;
        use std::sync::atomic::{AtomicU16, AtomicU8, Ordering::SeqCst};
        let (current, succeeded) = match target {
            // A field or an array element: cmpxchgb / cmpxchgw at its address.
            crate::native::native_args::UnsafeTarget::Memory { addr } if mask == 0xFF => {
                let a = unsafe { &*(addr as *const AtomicU8) };
                match a.compare_exchange(expected as u8, new_val as u8, SeqCst, SeqCst) {
                    Ok(v) => (v as i32, true),
                    Err(v) => (v as i32, false),
                }
            }
            crate::native::native_args::UnsafeTarget::Memory { addr } => {
                let a = unsafe { &*(addr as *const AtomicU16) };
                match a.compare_exchange(expected as u16, new_val as u16, SeqCst, SeqCst) {
                    Ok(v) => (v as i32, true),
                    Err(v) => (v as i32, false),
                }
            }
            _ => {
                let _cas_guard = vm_direct!(self, cas_lock).lock();
                let current = self.read_unsafe_target(&target)?.as_int();
                let succeeded = (current as u32 & mask) == (expected as u32 & mask);
                if succeeded {
                    self.write_unsafe_target(&target, types::Slot::int(new_val))?;
                }
                (current, succeeded)
            }
        };

        // Pop args + receiver, push result.
        let frame = self.frames.last_mut().unwrap();
        frame.stack_top -= total;
        let ret = if is_exchange {
            // compareAndExchange* returns the witness (prior value), sign-extended
            // to the sub-word width.
            if mask == 0xFF { types::Slot::int(current as i8 as i32) }
            else { types::Slot::int(current as i16 as i32) }
        } else {
            types::Slot::int(succeeded as i32)
        };
        let buf = self.arena.buf_mut();
        buf[frame.stack_top] = ret;
        frame.stack_top += 1;
        Ok(Some(()))
    }

}

/// (class, name, descriptor, function selector, arm) of every static
/// intrinsic; the id is selector << 8 | arm.
static STATIC_INTRINSICS: &[(&str, &str, &str, u8, u8)] = &[
    ("java/lang/Thread", "currentThread", "()Ljava/lang/Thread;", 9, 0),
    ("java/math/BigInteger", "implMulAdd", "([I[IIII)I", 1, 0),
    ("java/math/BigInteger", "implMultiplyToLen", "([II[II[I)[I", 1, 1),
    ("java/math/BigInteger", "implSquareToLen", "([II[II)[I", 1, 2),
    ("java/math/BigInteger", "shiftLeftImplWorker", "([I[IIII)V", 1, 3),
    ("java/lang/Math", "sin", "(D)D", 2, 0),
    ("java/lang/Math", "cos", "(D)D", 2, 1),
    ("java/lang/Math", "tan", "(D)D", 2, 2),
    ("java/lang/Math", "asin", "(D)D", 2, 3),
    ("java/lang/Math", "acos", "(D)D", 2, 4),
    ("java/lang/Math", "atan", "(D)D", 2, 5),
    ("java/lang/Math", "sinh", "(D)D", 2, 6),
    ("java/lang/Math", "cosh", "(D)D", 2, 7),
    ("java/lang/Math", "tanh", "(D)D", 2, 8),
    ("java/lang/Math", "exp", "(D)D", 2, 9),
    ("java/lang/Math", "log", "(D)D", 2, 10),
    ("java/lang/Math", "log10", "(D)D", 2, 11),
    ("java/lang/Math", "cbrt", "(D)D", 2, 12),
    ("java/lang/Math", "expm1", "(D)D", 2, 13),
    ("java/lang/Math", "log1p", "(D)D", 2, 14),
    ("java/lang/Math", "toRadians", "(D)D", 2, 15),
    ("java/lang/Math", "toDegrees", "(D)D", 2, 16),
    ("java/lang/Math", "pow", "(DD)D", 2, 17),
    ("java/lang/Math", "atan2", "(DD)D", 2, 18),
    ("java/lang/Math", "hypot", "(DD)D", 2, 19),
    ("java/lang/Math", "max", "(II)I", 2, 20),
    ("java/lang/StrictMath", "max", "(II)I", 2, 20),
    ("java/lang/Math", "min", "(II)I", 2, 21),
    ("java/lang/StrictMath", "min", "(II)I", 2, 21),
    ("java/lang/Math", "max", "(JJ)J", 2, 22),
    ("java/lang/StrictMath", "max", "(JJ)J", 2, 22),
    ("java/lang/Math", "min", "(JJ)J", 2, 23),
    ("java/lang/StrictMath", "min", "(JJ)J", 2, 23),
    ("java/lang/Math", "abs", "(I)I", 2, 24),
    ("java/lang/StrictMath", "abs", "(I)I", 2, 24),
    ("java/lang/Math", "abs", "(J)J", 2, 25),
    ("java/lang/StrictMath", "abs", "(J)J", 2, 25),
    ("java/lang/Math", "abs", "(F)F", 2, 26),
    ("java/lang/StrictMath", "abs", "(F)F", 2, 26),
    ("java/lang/Math", "abs", "(D)D", 2, 27),
    ("java/lang/StrictMath", "abs", "(D)D", 2, 27),
    ("java/lang/Math", "sqrt", "(D)D", 2, 28),
    ("java/lang/StrictMath", "sqrt", "(D)D", 2, 28),
    ("java/lang/Math", "ceil", "(D)D", 2, 29),
    ("java/lang/StrictMath", "ceil", "(D)D", 2, 29),
    ("java/lang/Math", "floor", "(D)D", 2, 30),
    ("java/lang/StrictMath", "floor", "(D)D", 2, 30),
    ("java/lang/Math", "round", "(F)I", 2, 31),
    ("java/lang/StrictMath", "round", "(F)I", 2, 31),
    ("java/lang/Math", "round", "(D)J", 2, 32),
    ("java/lang/StrictMath", "round", "(D)J", 2, 32),
    ("java/lang/Math", "addExact", "(II)I", 2, 33),
    ("java/lang/StrictMath", "addExact", "(II)I", 2, 33),
    ("java/lang/Math", "addExact", "(JJ)J", 2, 34),
    ("java/lang/StrictMath", "addExact", "(JJ)J", 2, 34),
    ("java/lang/Math", "multiplyExact", "(II)I", 2, 35),
    ("java/lang/StrictMath", "multiplyExact", "(II)I", 2, 35),
    ("java/lang/Math", "subtractExact", "(II)I", 2, 36),
    ("java/lang/StrictMath", "subtractExact", "(II)I", 2, 36),
    ("java/lang/Math", "floorMod", "(II)I", 2, 37),
    ("java/lang/StrictMath", "floorMod", "(II)I", 2, 37),
    ("java/lang/Math", "floorDiv", "(II)I", 2, 38),
    ("java/lang/StrictMath", "floorDiv", "(II)I", 2, 38),
    ("java/lang/Integer", "toString", "(I)Ljava/lang/String;", 3, 0),
    ("java/lang/Integer", "numberOfLeadingZeros", "(I)I", 3, 2),
    ("java/lang/Integer", "numberOfTrailingZeros", "(I)I", 3, 3),
    ("java/lang/Integer", "bitCount", "(I)I", 3, 4),
    ("java/lang/Integer", "reverse", "(I)I", 3, 5),
    ("java/lang/Integer", "reverseBytes", "(I)I", 3, 6),
    ("java/lang/Integer", "compareUnsigned", "(II)I", 3, 7),
    ("java/lang/Integer", "divideUnsigned", "(II)I", 3, 8),
    ("java/lang/Integer", "remainderUnsigned", "(II)I", 3, 9),
    ("java/lang/Long", "numberOfLeadingZeros", "(J)I", 4, 0),
    ("java/lang/Long", "numberOfTrailingZeros", "(J)I", 4, 1),
    ("java/lang/Long", "bitCount", "(J)I", 4, 2),
    ("java/lang/Long", "reverse", "(J)J", 4, 3),
    ("java/lang/Long", "reverseBytes", "(J)J", 4, 4),
    ("java/lang/Long", "compareUnsigned", "(JJ)I", 4, 5),
    ("java/lang/Float", "floatToRawIntBits", "(F)I", 5, 0),
    ("java/lang/Float", "intBitsToFloat", "(I)F", 5, 1),
    ("java/lang/Double", "doubleToRawLongBits", "(D)J", 6, 0),
    ("java/lang/Double", "longBitsToDouble", "(J)D", 6, 1),
    ("java/util/Objects", "requireNonNull", "(Ljava/lang/Object;)Ljava/lang/Object;", 7, 0),
    ("java/util/Objects", "checkIndex", "(II)I", 7, 1),
    ("jdk/internal/util/ArraysSupport", "vectorizedHashCode", "(Ljava/lang/Object;IIII)I", 8, 0),
    ("jdk/internal/util/ArraysSupport", "hashCodeOfUnsigned", "([BIII)I", 8, 1),
];
