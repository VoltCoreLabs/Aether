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

#[test]
fn tickets_only_belong_to_their_issuing_pool() {
    let mut left = Pool::default();
    let mut right = Pool::default();
    let left_frame = left.acquire().unwrap();
    let right_frame = right.acquire().unwrap();
    let right_second = right.acquire().unwrap();

    assert_ne!(left_frame, right_frame);
    assert!(!right.current(left_frame));
    assert!(!right.release(left_frame));
    assert!(!left.release(right_frame));
    assert!(right.current(right_frame));
    assert!(right.current(right_second));
    assert!(right.acquire().is_none());

    assert!(left.release(left_frame));
    assert!(right.release(right_frame));
    assert!(right.acquire().is_some());
}

#[test]
fn a_new_pool_does_not_inherit_the_previous_pools_tickets() {
    let retired = Pool::default().acquire().unwrap();
    let mut reopened = Pool::default();
    let active = reopened.acquire().unwrap();
    assert!(!reopened.current(retired));
    assert!(!reopened.release(retired));
    assert!(reopened.current(active));
}
