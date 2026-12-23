#![cfg(target_os = "linux")]
/// The work of `n` steps, in instructions; `None` where the kernel does not let a process count its own.
fn cost(n: u64) -> Option<i64> {
    let start = mem_sys::instructions()?;
    let mut x = 1u64;
    for i in 0..n {
        x = std::hint::black_box(x.wrapping_mul(31).wrapping_add(i));
    }
    Some(mem_sys::instructions()? - start)
}

#[test]
fn instructions_grow_with_the_work_of_the_calling_thread() {
    cost(1);
    let (Some(small), Some(large)) = (cost(100_000), cost(1_000_000)) else { return };
    let ratio = large as f64 / small as f64;
    assert!((9.0..11.0).contains(&ratio), "{small} then {large} instructions");
}
