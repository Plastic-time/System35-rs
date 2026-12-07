use system35_core::audio::{
    Error,
    completion::{DoneAction, EffectCompletionState, MAX_PENDING_DONE, MAX_PENDING_MESSAGES},
};

fn started(repeats: u16) -> EffectCompletionState {
    let mut state = EffectCompletionState::default();
    state.start(repeats);
    state.write_result(true);
    state
}

#[test]
fn initial_flags_match_the_effect_globals() {
    let mut state = EffectCompletionState::default();
    assert!(!state.logical_active());
    assert!(!state.header_in_queue());
    assert_eq!(state.remaining(), 1);
    assert_eq!(state.pending_done(), 0);
    assert_eq!(state.pending_messages(), 0);
    assert!(state.ready());
    assert_eq!(state.dispatch_one(), DoneAction::Ignore);
}

#[test]
fn open_notification_does_not_acknowledge_a_device_close() {
    let mut state = started(1);
    state.enqueue_opened().unwrap();
    assert_eq!(state.dispatch_one(), DoneAction::Ignore);
    assert!(
        !state.ready(),
        "WOM_OPEN is 0x3BB; only WOM_CLOSE 0x3BC sets the native ready flag"
    );
}

#[test]
fn physical_eof_does_not_dispatch_a_window_message() {
    let mut state = started(2);
    assert!(state.returned().unwrap());
    assert!(!state.returned().unwrap());
    assert!(state.logical_active());
    assert_eq!(state.remaining(), 2);
    assert_eq!(state.pending_done(), 1);
    assert_eq!(state.dispatch_one(), DoneAction::TryWrite);
    assert_eq!(state.remaining(), 1);
    assert!(!state.header_in_queue());
    state.write_result(true);
    state.returned().unwrap();
    assert_eq!(state.dispatch_one(), DoneAction::ResetClose);
    assert!(!state.logical_active());
}

#[test]
fn old_done_closes_the_new_one_shot_and_its_reset_done_survives() {
    let mut state = started(1);
    state.reset().unwrap();
    state.start(1);
    state.write_result(true);
    assert_eq!(state.pending_done(), 1);
    assert_eq!(state.dispatch_one(), DoneAction::ResetClose);
    assert!(!state.logical_active());
    assert!(state.header_in_queue());
    state.reset().unwrap();
    assert_eq!(state.pending_done(), 1);
    assert_eq!(state.dispatch_one(), DoneAction::Ignore);
}

#[test]
fn reset_after_natural_eof_does_not_post_a_second_done() {
    let mut state = started(1);
    state.returned().unwrap();
    assert!(!state.reset().unwrap());
    assert!(!state.reset().unwrap());
    assert_eq!(state.pending_done(), 1);
}

#[test]
fn a_busy_write_failure_does_not_undo_the_current_repeat_decrement() {
    let mut state = started(1);
    state.reset().unwrap();
    state.start(2);
    state.write_result(true);
    assert_eq!(state.dispatch_one(), DoneAction::TryWrite);
    state.write_result(false);
    assert!(state.header_in_queue());
    assert!(state.logical_active());
    assert_eq!(state.remaining(), 1);
    state.returned().unwrap();
    assert_eq!(state.dispatch_one(), DoneAction::ResetClose);
}

#[test]
fn infinite_repeats_do_not_decrement_after_stale_or_natural_done() {
    let mut state = started(1);
    state.reset().unwrap();
    state.start(0);
    state.write_result(true);
    assert_eq!(state.dispatch_one(), DoneAction::TryWrite);
    state.write_result(false);
    assert!(state.infinite());
    assert_eq!(state.remaining(), 0);
    state.returned().unwrap();
    assert_eq!(state.dispatch_one(), DoneAction::TryWrite);
    state.write_result(true);
    assert!(state.header_in_queue());
    assert_eq!(state.remaining(), 0);
}

#[test]
fn one_dispatch_leaves_the_other_queued_messages_for_later_pumps() {
    let mut state = started(1);
    state.reset().unwrap();
    state.start(1);
    state.write_result(true);
    state.reset().unwrap();
    state.start(3);
    state.write_result(true);
    assert_eq!(state.pending_done(), 2);
    assert_eq!(state.dispatch_one(), DoneAction::TryWrite);
    assert_eq!(state.pending_done(), 1);
    assert_eq!(state.remaining(), 2);
}

#[test]
fn closing_preserves_pending_messages_and_failed_initial_write_stays_active() {
    let mut state = started(1);
    state.reset().unwrap();
    state.close();
    state.start(1);
    state.write_result(false);
    assert!(state.logical_active());
    assert!(!state.header_in_queue());
    assert_eq!(state.dispatch_one(), DoneAction::ResetClose);
}

#[test]
fn pending_done_limit_is_checked_before_changing_header_ownership() {
    let mut state = EffectCompletionState::default();
    for _ in 0..MAX_PENDING_DONE {
        state.start(1);
        state.write_result(true);
        state.returned().unwrap();
    }
    state.start(1);
    state.write_result(true);
    assert!(
        matches!(state.returned(), Err(Error::Limit { actual, maximum, .. }) if actual == u64::from(MAX_PENDING_DONE) + 1 && maximum == u64::from(MAX_PENDING_DONE))
    );
    assert_eq!(state.pending_done(), MAX_PENDING_DONE);
    assert!(state.header_in_queue());
}

#[test]
fn opening_is_an_explicit_input_and_occupies_one_dispatch_before_done() {
    let mut state = started(1);
    assert!(!state.ready());
    assert_eq!(state.pending_messages(), 0);
    assert!(!state.prepare());
    state.enqueue_opened().unwrap();
    state.returned().unwrap();
    assert_eq!(state.pending_messages(), 2);
    assert_eq!(state.pending_done(), 1);
    assert_eq!(state.dispatch_one(), DoneAction::Ignore);
    assert!(!state.ready());
    assert!(state.logical_active());
    assert_eq!(state.pending_done(), 1);
    assert_eq!(state.dispatch_one(), DoneAction::ResetClose);
}

#[test]
fn prepare_filters_close_without_consuming_an_older_open_or_done() {
    let mut state = started(1);
    state.enqueue_opened().unwrap();
    state.returned().unwrap();
    state.enqueue_closed().unwrap();
    state.start(2);
    assert!(state.prepare());
    assert!(state.ready());
    assert_eq!(state.pending_messages(), 2);
    assert_eq!(state.pending_done(), 1);
    assert_eq!(state.dispatch_one(), DoneAction::Ignore);
    assert_eq!(state.dispatch_one(), DoneAction::TryWrite);
    assert_eq!(state.remaining(), 1);
}

#[test]
fn preparing_an_already_ready_device_does_not_remove_a_queued_open() {
    let mut state = EffectCompletionState::default();
    state.enqueue_opened().unwrap();
    assert!(state.prepare());
    assert_eq!(state.pending_messages(), 1);
    assert_eq!(state.dispatch_one(), DoneAction::Ignore);
    assert_eq!(state.pending_messages(), 0);
}

#[test]
fn open_preserves_the_cascaded_done_for_a_third_voice() {
    let mut state = started(1);
    state.enqueue_opened().unwrap();
    assert_eq!(state.dispatch_one(), DoneAction::Ignore);
    assert!(!state.ready());
    state.reset().unwrap();
    state.enqueue_closed().unwrap();
    assert!(state.prepare());
    state.start(1);
    state.enqueue_opened().unwrap();
    state.write_result(true);
    assert_eq!(state.dispatch_one(), DoneAction::ResetClose);
    state.reset().unwrap();
    state.enqueue_closed().unwrap();
    state.close();
    assert_eq!(state.pending_messages(), 3);
    assert_eq!(state.pending_done(), 1);
    // One unrelated handler consumes OPEN, leaving the cascaded DONE intact.
    assert_eq!(state.dispatch_one(), DoneAction::Ignore);
    assert!(!state.ready());
    assert!(state.prepare());
    state.start(1);
    state.enqueue_opened().unwrap();
    state.write_result(true);
    assert_eq!(state.dispatch_one(), DoneAction::ResetClose);
    assert!(!state.logical_active());
    assert_eq!(state.pending_messages(), 1);
    assert_eq!(state.pending_done(), 0);
}

#[test]
fn open_close_and_done_share_one_bounded_fifo() {
    let mut state = EffectCompletionState::default();
    for _ in 0..MAX_PENDING_MESSAGES {
        state.enqueue_opened().unwrap();
    }
    assert!(matches!(state.enqueue_opened(), Err(Error::Limit { .. })));
    state.start(1);
    state.write_result(true);
    let before = state.clone();
    assert!(matches!(state.enqueue_closed(), Err(Error::Limit { .. })));
    assert_eq!(state, before, "a failed CLOSE enqueue must be atomic");
    assert!(matches!(state.returned(), Err(Error::Limit { .. })));
    assert_eq!(state, before, "a failed DONE enqueue must be atomic");
    assert!(state.header_in_queue());
    assert_eq!(state.pending_messages(), MAX_PENDING_MESSAGES);
    assert_eq!(state.pending_done(), 0);
    assert_eq!(state.dispatch_one(), DoneAction::Ignore);
    assert!(state.returned().unwrap());
    assert_eq!(state.pending_messages(), MAX_PENDING_MESSAGES);
    assert_eq!(state.pending_done(), 1);
}

#[test]
fn close_sets_ready_only_when_dispatched_and_does_not_clear_current_active() {
    let mut state = started(2);
    state.enqueue_closed().unwrap();
    assert!(!state.ready());
    assert_eq!(state.dispatch_one(), DoneAction::Ignore);
    assert!(state.ready());
    assert!(state.logical_active());
    assert!(state.header_in_queue());
    assert_eq!(state.remaining(), 2);
}

#[test]
fn prepare_does_not_remove_close_when_already_ready() {
    let mut state = EffectCompletionState::default();
    state.enqueue_closed().unwrap();
    assert!(state.prepare());
    assert_eq!(state.pending_messages(), 1);
    assert_eq!(state.dispatch_one(), DoneAction::Ignore);
    assert_eq!(state.pending_messages(), 0);
}
