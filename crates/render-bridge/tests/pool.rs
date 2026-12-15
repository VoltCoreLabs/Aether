use render_bridge::pool::Pool;
#[test]
fn old_ack_cannot_free_a_reused_slot() {
    let mut pool = Pool::default();
    let a = pool.acquire().unwrap();
    let b = pool.acquire().unwrap();
    assert!(pool.acquire().is_none());
    assert!(pool.release(a));
    let c = pool.acquire().unwrap();
    assert_ne!(a, c);
    assert!(!pool.release(a));
    assert!(pool.acquire().is_none());
    assert!(pool.release(b));
    assert!(pool.release(c));
}
#[test]
fn resize_retires_but_does_not_recycle_in_flight_frames() {
    let mut pool = Pool::default();
    let a = pool.acquire().unwrap();
    pool.resize();
    assert!(!pool.current(a));
    let b = pool.acquire().unwrap();
    assert!(pool.current(b));
    assert!(pool.acquire().is_none());
    assert!(pool.release(a));
    assert!(pool.acquire().is_some());
}
