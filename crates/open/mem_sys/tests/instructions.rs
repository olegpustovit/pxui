//! The retired-instruction count follows the work of the calling thread, wherever the scheduler puts it.
#[test]
fn instructions_count_this_threads_work() {
    let Some(start) = mem_sys::instructions() else { eprintln!("skipped: no retired-instruction count on this system"); return };
    let work = |n: u64| (0..n).fold(0u64, |sum, i| std::hint::black_box(sum ^ i));
    let mut last = start;
    let mut spent = |n| {
        work(n);
        let now = mem_sys::instructions().expect("the counter stays open");
        let spent = now - last;
        last = now;
        spent
    };
    let (one, ten) = (spent(1_000_000), spent(10_000_000));
    assert!(one >= 1_000_000, "{one}");
    assert!((8.0..12.0).contains(&(ten as f64 / one as f64)), "{ten} against {one}");
}
