//! The pure Todoist sync scheduler: time is injected, nothing sleeps and nothing reads a clock.

use std::time::{Duration, Instant};

use shards::todoist::schedule::Schedule;

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

/// Move the injected clock to `at` and report whether a sync is due then.
fn due_at(schedule: &Schedule, start: Instant, at: u64) -> bool {
    schedule.due(start + secs(at))
}

#[test]
fn the_first_sync_is_due_at_start() {
    let start = Instant::now();
    let schedule = Schedule::new(300, true, start);
    assert!(due_at(&schedule, start, 0));
    assert_eq!(schedule.failures(), 0);
}

#[test]
fn after_an_ok_the_next_sync_is_due_at_the_interval() {
    let start = Instant::now();
    let mut schedule = Schedule::new(300, true, start);
    schedule.record_ok(start + secs(5));
    assert!(!due_at(&schedule, start, 5));
    assert!(!due_at(&schedule, start, 304));
    assert!(due_at(&schedule, start, 305));
    assert!(due_at(&schedule, start, 10_000));
    assert_eq!(schedule.next_due(), Some(start + secs(305)));
}

#[test]
fn errors_back_off_30_60_120_up_to_900_seconds() {
    let start = Instant::now();
    let mut schedule = Schedule::new(300, true, start);
    let mut now = start;
    let mut delays = Vec::new();
    for _ in 0..8 {
        schedule.record_err(now);
        let due = schedule.next_due().expect("scheduled");
        delays.push(due.duration_since(now).as_secs());
        now = due;
    }
    assert_eq!(delays, vec![30, 60, 120, 240, 480, 900, 900, 900]);
    assert_eq!(schedule.failures(), 8);
}

#[test]
fn an_error_is_not_due_before_its_delay_and_is_due_at_it() {
    let start = Instant::now();
    let mut schedule = Schedule::new(300, true, start);
    schedule.record_err(start);
    assert!(!due_at(&schedule, start, 29));
    assert!(due_at(&schedule, start, 30));
}

#[test]
fn an_ok_resets_the_backoff() {
    let start = Instant::now();
    let mut schedule = Schedule::new(300, true, start);
    schedule.record_err(start);
    schedule.record_err(start + secs(30));
    assert_eq!(schedule.failures(), 2);
    schedule.record_ok(start + secs(90));
    assert_eq!(schedule.failures(), 0);
    assert_eq!(schedule.next_due(), Some(start + secs(390)));
    schedule.record_err(start + secs(390));
    assert_eq!(
        schedule.next_due(),
        Some(start + secs(420)),
        "the first error after an ok waits 30 s again"
    );
}

#[test]
fn busy_reschedules_at_the_interval_without_counting_a_failure() {
    let start = Instant::now();
    let mut schedule = Schedule::new(300, true, start);
    schedule.record_err(start);
    assert_eq!(schedule.failures(), 1);
    schedule.record_busy(start + secs(30));
    assert_eq!(schedule.failures(), 1, "busy neither adds nor clears");
    assert_eq!(schedule.next_due(), Some(start + secs(330)));
    assert!(!due_at(&schedule, start, 329));
    assert!(due_at(&schedule, start, 330));
}

#[test]
fn a_zero_interval_is_never_due() {
    let start = Instant::now();
    let mut schedule = Schedule::new(0, true, start);
    assert!(!schedule.enabled());
    assert!(!due_at(&schedule, start, 0));
    schedule.record_ok(start);
    schedule.record_err(start);
    schedule.record_busy(start);
    assert!(!due_at(&schedule, start, 1_000_000));
    assert_eq!(schedule.next_due(), None);
}

#[test]
fn background_false_is_never_due() {
    let start = Instant::now();
    let mut schedule = Schedule::new(300, false, start);
    assert!(!schedule.enabled());
    assert!(!due_at(&schedule, start, 0));
    schedule.record_ok(start);
    assert!(!due_at(&schedule, start, 1_000_000));
    assert_eq!(schedule.next_due(), None);
}

#[test]
fn wait_is_the_time_to_the_next_due_capped_and_never_negative() {
    let start = Instant::now();
    let mut schedule = Schedule::new(300, true, start);
    assert_eq!(schedule.wait(start, secs(1)), Duration::ZERO, "due now");
    schedule.record_ok(start);
    assert_eq!(schedule.wait(start, secs(1)), secs(1), "capped");
    assert_eq!(schedule.wait(start + secs(299), secs(5)), secs(1));
    assert_eq!(schedule.wait(start + secs(400), secs(5)), Duration::ZERO);
    let off = Schedule::new(0, true, start);
    assert_eq!(off.wait(start, secs(5)), secs(5), "off waits the cap");
}

#[test]
fn a_scaled_schedule_keeps_every_ratio() {
    let start = Instant::now();
    let unit = Duration::from_millis(10);
    let mut schedule = Schedule::scaled(5, true, start, unit);
    schedule.record_ok(start);
    assert_eq!(schedule.next_due(), Some(start + Duration::from_millis(50)));
    schedule.record_err(start);
    assert_eq!(
        schedule.next_due(),
        Some(start + Duration::from_millis(300))
    );
    schedule.record_err(start);
    assert_eq!(
        schedule.next_due(),
        Some(start + Duration::from_millis(600))
    );
}
