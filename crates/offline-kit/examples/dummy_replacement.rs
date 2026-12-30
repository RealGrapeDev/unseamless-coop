//! Replacements for the test target's functions: faster or merely different code with the same results, and copies with
//! a planted fault of one bit.

use std::arch::x86_64::*;

#[repr(C)]
struct Node {
    left: *mut Node,
    right: *mut Node,
    value: u64,
    weight: f32,
    visits: u32,
    name: [u8; 40],
}

/// The same tree walk with a stack of its own instead of recursion.
#[unsafe(no_mangle)]
extern "C" fn tree_same(root: *mut Node, add: u64, scale: f32) -> u64 {
    let mut stack = [(std::ptr::null_mut::<Node>(), 0u64); 64];
    stack[0] = (root, add);
    let (mut n, mut sum) = (1, 0u64);
    while n > 0 {
        n -= 1;
        let (node, add) = stack[n];
        if node.is_null() {
            continue;
        }
        // SAFETY: the same nodes the original visits.
        let node = unsafe { &mut *node };
        node.visits += 1;
        node.weight *= scale;
        node.value = node.value.rotate_left(7) ^ add;
        sum = sum.wrapping_add(node.value);
        stack[n] = (node.right, add + 2);
        stack[n + 1] = (node.left, add + 1);
        n += 2;
    }
    sum
}

/// Two vertices at a time with AVX, the same operations in the same order.
#[target_feature(enable = "avx")]
unsafe fn skin_avx(out: *mut [f32; 4], vertices: *const [f32; 4], bones: *const u32, matrices: *const [[f32; 4]; 4], count: usize) {
    // SAFETY: the original's arguments.
    unsafe {
        let mut i = 0;
        while i + 1 < count {
            let (a, b) = (matrices.add(*bones.add(i) as usize), matrices.add(*bones.add(i + 1) as usize));
            let row = |k: usize| _mm256_set_m128(_mm_loadu_ps((*b)[k].as_ptr()), _mm_loadu_ps((*a)[k].as_ptr()));
            let v = _mm256_loadu_ps(vertices.add(i).cast());
            let mut s = _mm256_mul_ps(row(0), _mm256_permute_ps::<0x00>(v));
            s = _mm256_add_ps(s, _mm256_mul_ps(row(1), _mm256_permute_ps::<0x55>(v)));
            s = _mm256_add_ps(s, _mm256_mul_ps(row(2), _mm256_permute_ps::<0xaa>(v)));
            _mm256_storeu_ps(out.add(i).cast(), _mm256_add_ps(s, row(3)));
            i += 2;
        }
        if i < count {
            let (m, v) = (&*matrices.add(*bones.add(i) as usize), &*vertices.add(i));
            *out.add(i) = std::array::from_fn(|k| m[0][k] * v[0] + m[1][k] * v[1] + m[2][k] * v[2] + m[3][k]);
        }
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn skin_same(
    out: *mut [f32; 4],
    vertices: *const [f32; 4],
    bones: *const u32,
    matrices: *const [[f32; 4]; 4],
    count: usize,
) {
    // SAFETY: every processor this runs on has AVX.
    unsafe { skin_avx(out, vertices, bones, matrices, count) }
}

/// One bit of one number in 24000 is wrong.
#[unsafe(no_mangle)]
unsafe extern "C" fn skin_one_bit(
    out: *mut [f32; 4],
    vertices: *const [f32; 4],
    bones: *const u32,
    matrices: *const [[f32; 4]; 4],
    count: usize,
) {
    // SAFETY: as above.
    unsafe {
        skin_avx(out, vertices, bones, matrices, count);
        let p = (&raw mut (*out.add(4321.min(count - 1)))[2]).cast::<u32>();
        *p ^= 1;
    }
}

/// The work is right but it also writes somewhere it should not, and returns something else.
#[unsafe(no_mangle)]
extern "C" fn tree_strays(root: *mut Node, add: u64, scale: f32) -> u64 {
    let sum = tree_same(root, add, scale);
    // SAFETY: a node of the tree.
    unsafe { (*(*(*root).left).left).name[39] ^= 0x10 };
    sum ^ 1 << 40
}

#[unsafe(no_mangle)]
unsafe extern "C" fn inner_same(node: *mut Node, row: *const [f32; 4], n: u64) {
    // SAFETY: the original's arguments.
    unsafe {
        (*node).value ^= n;
        (*node).weight += (*row)[3] * (*row)[0];
    }
}
