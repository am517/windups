//! Portable inner product for packed `f32` vectors.
//!
//! The loop is written so LLVM can auto-vectorize it. There are no
//! architecture-specific intrinsics and no extra crates, so the same code
//! runs on a computer and on a phone.

/// Dot product of two equal-length slices. If the lengths differ, only the
/// shared prefix is used; callers should pass matching dimensions.
#[inline]
pub fn dot(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().min(b.len());
    let a = &a[..n];
    let b = &b[..n];
    // Eight independent accumulators keep a tight inner loop that LLVM can
    // turn into SIMD on x86 and NEON on ARM.
    let mut acc = [0.0f32; 8];
    let mut i = 0;
    while i + 8 <= n {
        acc[0] += a[i] * b[i];
        acc[1] += a[i + 1] * b[i + 1];
        acc[2] += a[i + 2] * b[i + 2];
        acc[3] += a[i + 3] * b[i + 3];
        acc[4] += a[i + 4] * b[i + 4];
        acc[5] += a[i + 5] * b[i + 5];
        acc[6] += a[i + 6] * b[i + 6];
        acc[7] += a[i + 7] * b[i + 7];
        i += 8;
    }
    let mut s = 0.0;
    for c in acc {
        s += c;
    }
    while i < n {
        s += a[i] * b[i];
        i += 1;
    }
    s
}

/// L2 norm of `v`.
#[inline]
pub fn norm(v: &[f32]) -> f32 {
    dot(v, v).sqrt()
}

/// Scale `v` to unit length in place. A zero vector is left unchanged.
/// Returns the original L2 norm.
#[inline]
pub fn unit(v: &mut [f32]) -> f32 {
    let n = norm(v);
    if n > 0.0 {
        let s = 1.0 / n;
        for x in v.iter_mut() {
            *x *= s;
        }
    }
    n
}

/// Cosine similarity, matching the older per-query path: 0 when either side is
/// empty or the lengths differ.
pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let d = dot(a, b);
    let na = norm(a);
    let nb = norm(b);
    if na == 0.0 || nb == 0.0 {
        0.0
    } else {
        d / (na * nb)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_vectors_and_zero_are_handled() {
        let mut v = vec![3.0, 4.0];
        assert!((unit(&mut v) - 5.0).abs() < 1e-6);
        assert!((norm(&v) - 1.0).abs() < 1e-6);
        assert!((dot(&[1.0, 0.0], &[0.0, 1.0])).abs() < 1e-6);
        assert_eq!(cosine(&[1.0, 0.0], &[0.0, 1.0]), 0.0);
        assert_eq!(cosine(&[1.0], &[1.0, 0.0]), 0.0);
        let mut z = vec![0.0, 0.0];
        assert_eq!(unit(&mut z), 0.0);
        assert_eq!(z, vec![0.0, 0.0]);
        assert_eq!(cosine(&[0.0, 0.0], &[1.0, 0.0]), 0.0);
    }
}
