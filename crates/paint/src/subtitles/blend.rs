//! Masks blended by the CPU into premultiplied RGBA, eight pixels at a time with NEON.

use super::Tint;
#[cfg(target_arch = "aarch64")]
use core::arch::aarch64::*;
#[cfg(all(target_arch = "arm", target_feature = "neon"))]
use core::arch::arm::*;

fn div255(x: u32) -> u32 {
    (x + 128 + ((x + 128) >> 8)) >> 8
}

fn blend_scalar(mask: &[u8], to: &mut [u32], tint: Tint) {
    let [r, g, b] = tint.rgb;
    for (&m, d) in mask.iter().zip(to) {
        let k = div255(m as u32 * tint.opacity);
        if k == 0 {
            continue;
        }
        let kept = 255 - k;
        let [dr, dg, db, da] = d.to_le_bytes().map(u32::from);
        *d = u32::from_le_bytes([
            div255(r * k + dr * kept) as u8,
            div255(g * k + dg * kept) as u8,
            div255(b * k + db * kept) as u8,
            (k + div255(da * kept)) as u8,
        ]);
    }
}

#[cfg(any(
    target_arch = "aarch64",
    all(target_arch = "arm", target_feature = "neon")
))]
mod neon {
    use super::*;

    #[inline(always)]
    unsafe fn div255x8(x: uint16x8_t) -> uint8x8_t {
        unsafe { vraddhn_u16(x, vrshrq_n_u16::<8>(x)) }
    }

    /// Eight pixels, with the same sums as `blend_scalar`.
    #[inline(always)]
    unsafe fn blend8(mask: uint8x8_t, to: *mut u32, [r, g, b, o]: [uint8x8_t; 4]) {
        unsafe {
            let k = div255x8(vmull_u8(mask, o));
            #[cfg(target_arch = "aarch64")]
            if vmaxv_u8(k) == 0 {
                return;
            }
            let kept = vmvn_u8(k);
            let mut d = vld4_u8(to.cast());
            d.0 = div255x8(vmlal_u8(vmull_u8(r, k), d.0, kept));
            d.1 = div255x8(vmlal_u8(vmull_u8(g, k), d.1, kept));
            d.2 = div255x8(vmlal_u8(vmull_u8(b, k), d.2, kept));
            d.3 = vadd_u8(k, div255x8(vmull_u8(d.3, kept)));
            vst4_u8(to.cast(), d);
        }
    }

    /// The whole eights of a row; returns how many pixels that was.
    pub fn blend(mask: &[u8], to: &mut [u32], tint: Tint) -> usize {
        let n = mask.len().min(to.len());
        let mut x = 0;
        unsafe {
            let [r, g, b] = tint.rgb.map(|c| vdup_n_u8(c as u8));
            let vectors = [r, g, b, vdup_n_u8(tint.opacity as u8)];
            #[cfg(target_arch = "aarch64")]
            {
                let [r, g, b] = tint.rgb;
                let solid = vdupq_n_u32(r | g << 8 | b << 16 | 0xff << 24);
                // Most of a mask is empty, and full coverage by an opaque colour is just the colour.
                while x + 16 <= n {
                    let m = vld1q_u8(mask.as_ptr().add(x));
                    let at = to.as_mut_ptr().add(x);
                    if vmaxvq_u8(m) == 0 {
                    } else if tint.opacity == 255 && vminvq_u8(m) == 255 {
                        for i in 0..4 {
                            vst1q_u32(at.add(i * 4), solid);
                        }
                    } else {
                        blend8(vget_low_u8(m), at, vectors);
                        blend8(vget_high_u8(m), at.add(8), vectors);
                    }
                    x += 16;
                }
            }
            while x + 8 <= n {
                blend8(
                    vld1_u8(mask.as_ptr().add(x)),
                    to.as_mut_ptr().add(x),
                    vectors,
                );
                x += 8;
            }
        }
        x
    }
}

/// A row of a mask over the row of blended pixels it covers.
pub fn blend_row(mask: &[u8], to: &mut [u32], tint: Tint) {
    #[cfg(any(
        target_arch = "aarch64",
        all(target_arch = "arm", target_feature = "neon")
    ))]
    let done = neon::blend(mask, to, tint);
    #[cfg(not(any(
        target_arch = "aarch64",
        all(target_arch = "arm", target_feature = "neon")
    )))]
    let done = 0;
    blend_scalar(&mask[done..], &mut to[done..], tint);
}
