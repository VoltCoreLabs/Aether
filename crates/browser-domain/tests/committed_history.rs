use browser_domain::{
    BrowserCommand::{
        CloseWindow, CreatePrivateProfile, CreateProfile, CreateWorkspace, OpenWindow,
    },
    BrowserEvent, BrowserState, ProfileId, WindowId, WorkspaceId,
    history::{
        CommitId, ConfirmedVisit, HistoryError, HistoryPageId, HistoryProjection, RecordVisit,
    },
};
use std::num::NonZeroUsize;

fn profile(n: u64) -> ProfileId {
    ProfileId::new(n).unwrap()
}

fn window(n: u64) -> WindowId {
    WindowId::new(n).unwrap()
}

fn setup() -> (BrowserState, Vec<BrowserEvent>) {
    let mut model = BrowserState::default();
    let mut events = Vec::new();
    for n in 1..=3 {
        let id = profile(n);
        let workspace_id = WorkspaceId::new(n).unwrap();
        let name = "Profile".into();
        let create = if n == 3 {
            CreatePrivateProfile { id, name }
        } else {
            CreateProfile { id, name }
        };
        for command in [
            create,
            CreateWorkspace {
                id: workspace_id,
                profile_id: id,
                name: "Space".into(),
            },
            OpenWindow {
                id: window(n),
                profile_id: id,
                workspace_id,
            },
        ] {
            events.extend(model.dispatch(command).unwrap());
        }
    }
    (model, events)
}

fn visit(id: u64, from: u64, page: u64) -> ConfirmedVisit {
    ConfirmedVisit {
        id: CommitId::new(id).unwrap(),
        window_id: window(from),
        page: HistoryPageId::new(page).unwrap(),
    }
}

#[test]
fn confirmation_order_and_exact_dedup_are_deterministic_with_a_positive_budget() {
    let (model, _) = setup();
    let mut history =
        HistoryProjection::new(&model, profile(1), NonZeroUsize::new(2).unwrap()).unwrap();
    let a = visit(7, 1, 1);
    let b = visit(6, 1, 1);
    assert_eq!(
        history.record_confirmed(&model, a),
        Ok(RecordVisit::Recorded)
    );
    assert_eq!(
        history.record_confirmed(&model, a),
        Ok(RecordVisit::AlreadyRecorded)
    );
    assert_eq!(
        history.record_confirmed(&model, b),
        Ok(RecordVisit::Recorded)
    );
    assert_eq!(history.entries(&model).unwrap(), [a, b]);
    assert_eq!(
        history.record_confirmed(&model, a),
        Ok(RecordVisit::AlreadyRecorded)
    );
    assert_eq!(
        history.record_confirmed(&model, visit(7, 1, 2)),
        Err(HistoryError::ConflictingCommit)
    );
    assert_eq!(
        history.record_confirmed(&model, visit(8, 1, 1)),
        Err(HistoryError::Full)
    );
    assert_eq!(history.entries(&model).unwrap(), [a, b]);
    assert!(CommitId::new(0).is_none());
    assert!(HistoryPageId::new(0).is_none());
}

#[test]
fn an_independent_replay_cannot_read_or_append_to_an_existing_projection() {
    let (model, events) = setup();
    let mut replay = BrowserState::default();
    for event in events {
        replay.reduce(event).unwrap();
    }
    let (independent, _) = setup();
    assert_eq!(model, replay);
    assert_eq!(model, independent);
    let mut history = HistoryProjection::new(&model, profile(1), NonZeroUsize::MIN).unwrap();
    let a = visit(7, 1, 1);
    for other in [&replay, &independent] {
        assert_eq!(
            history.record_confirmed(other, a),
            Err(HistoryError::DifferentOpening)
        );
        assert_eq!(history.entries(other), Err(HistoryError::DifferentOpening));
    }
    assert!(history.entries(&model).unwrap().is_empty());
    assert_eq!(
        history.record_confirmed(&model.clone(), a),
        Ok(RecordVisit::Recorded)
    );
    assert_eq!(history.entries(&model).unwrap(), [a]);
    let mut second = HistoryProjection::new(&replay, profile(1), NonZeroUsize::MIN).unwrap();
    assert_eq!(
        second.record_confirmed(&replay, a),
        Ok(RecordVisit::Recorded)
    );
    assert_eq!(second.entries(&replay), history.entries(&model));
}

#[test]
fn only_a_current_regular_profile_and_its_own_live_window_can_record() {
    let (mut model, _) = setup();
    assert!(matches!(
        HistoryProjection::new(&model, profile(3), NonZeroUsize::MIN),
        Err(HistoryError::PrivateProfile)
    ));
    assert!(matches!(
        HistoryProjection::new(&model, profile(4), NonZeroUsize::MIN),
        Err(HistoryError::ProfileNotFound)
    ));
    let mut history =
        HistoryProjection::new(&model, profile(1), NonZeroUsize::new(2).unwrap()).unwrap();
    let a = visit(7, 1, 1);
    assert_eq!(
        history.record_confirmed(&model, a),
        Ok(RecordVisit::Recorded)
    );
    for n in [2, 3] {
        assert_eq!(
            history.record_confirmed(&model, visit(8, n, 2)),
            Err(HistoryError::WindowOutsideProfile)
        );
        assert_eq!(history.entries(&model).unwrap(), [a]);
    }
    assert_eq!(
        history.record_confirmed(&model, visit(8, 9, 2)),
        Err(HistoryError::WindowNotFound)
    );
    model
        .dispatch(CloseWindow {
            window_id: window(1),
        })
        .unwrap();
    assert_eq!(
        history.record_confirmed(&model, visit(8, 1, 1)),
        Err(HistoryError::WindowNotFound)
    );
    assert_eq!(history.entries(&model).unwrap(), [a]);
}

#[test]
fn deletion_removes_only_the_exact_commit_and_preserves_surviving_order() {
    let (model, _) = setup();
    let mut history =
        HistoryProjection::new(&model, profile(1), NonZeroUsize::new(3).unwrap()).unwrap();
    let mut other = HistoryProjection::new(&model, profile(2), NonZeroUsize::MIN).unwrap();
    let first = visit(9, 1, 1);
    let removed = visit(6, 1, 1);
    let last = visit(7, 1, 1);
    let unrelated = visit(6, 2, 1);
    for record in [first, removed, last] {
        assert_eq!(
            history.record_confirmed(&model, record),
            Ok(RecordVisit::Recorded)
        );
    }
    assert_eq!(
        other.record_confirmed(&model, unrelated),
        Ok(RecordVisit::Recorded)
    );

    assert_eq!(history.delete_visit(&model, removed.id), Ok(true));
    assert_eq!(history.delete_visit(&model, removed.id), Ok(false));
    assert_eq!(history.entries(&model).unwrap(), [first, last]);
    assert_eq!(other.entries(&model).unwrap(), [unrelated]);
    assert_eq!(
        history.record_confirmed(&model, last),
        Ok(RecordVisit::AlreadyRecorded)
    );
}

#[test]
fn deleted_ids_share_the_original_budget_without_restoring_the_deleted_visit() {
    let (model, _) = setup();
    let mut history =
        HistoryProjection::new(&model, profile(1), NonZeroUsize::new(2).unwrap()).unwrap();
    let a = visit(7, 1, 1);
    let b = visit(8, 1, 1);
    let fresh = visit(9, 1, 1);

    assert_eq!(
        history.record_confirmed(&model, a),
        Ok(RecordVisit::Recorded)
    );
    assert_eq!(history.delete_visit(&model, a.id), Ok(true));
    for retry in [a, visit(7, 1, 2)] {
        assert_eq!(
            history.record_confirmed(&model, retry),
            Err(HistoryError::DeletedCommit)
        );
        assert!(history.entries(&model).unwrap().is_empty());
    }
    for unknown in [b.id, fresh.id] {
        assert_eq!(history.delete_visit(&model, unknown), Ok(false));
    }
    assert_eq!(
        history.record_confirmed(&model, b),
        Ok(RecordVisit::Recorded)
    );
    assert_eq!(history.delete_visit(&model, b.id), Ok(true));
    assert_eq!(
        history.record_confirmed(&model, fresh),
        Err(HistoryError::Full)
    );
    assert_eq!(
        history.record_confirmed(&model, b),
        Err(HistoryError::DeletedCommit)
    );
    assert!(history.entries(&model).unwrap().is_empty());
}

#[test]
fn deletion_requires_the_current_profile_opening_even_when_its_window_has_closed() {
    let (mut model, events) = setup();
    let mut replay = BrowserState::default();
    for event in events {
        replay.reduce(event).unwrap();
    }
    let mut private = BrowserState::default();
    private
        .dispatch(CreatePrivateProfile {
            id: profile(1),
            name: "Same numeric ID".into(),
        })
        .unwrap();
    let missing = BrowserState::default();
    let mut history = HistoryProjection::new(&model, profile(1), NonZeroUsize::MIN).unwrap();
    let visit = visit(7, 1, 1);
    assert_eq!(
        history.record_confirmed(&model, visit),
        Ok(RecordVisit::Recorded)
    );

    for (state, error) in [
        (&replay, HistoryError::DifferentOpening),
        (&private, HistoryError::PrivateProfile),
        (&missing, HistoryError::ProfileNotFound),
    ] {
        assert_eq!(history.delete_visit(state, visit.id), Err(error));
        assert_eq!(history.entries(&model).unwrap(), [visit]);
    }

    model
        .dispatch(CloseWindow {
            window_id: window(1),
        })
        .unwrap();
    assert_eq!(history.delete_visit(&model.clone(), visit.id), Ok(true));
    assert!(history.entries(&model).unwrap().is_empty());
}

#[test]
fn clearing_one_profile_retains_deleted_ids_within_the_original_budget() {
    let (model, _) = setup();
    let mut history =
        HistoryProjection::new(&model, profile(1), NonZeroUsize::new(4).unwrap()).unwrap();
    let mut other = HistoryProjection::new(&model, profile(2), NonZeroUsize::MIN).unwrap();
    let [a, b, c, fresh, overflow] = [7, 8, 9, 10, 11].map(|id| visit(id, 1, 1));
    let unrelated = visit(8, 2, 1);
    for record in [a, b, c] {
        assert_eq!(
            history.record_confirmed(&model, record),
            Ok(RecordVisit::Recorded)
        );
    }
    assert_eq!(history.delete_visit(&model, a.id), Ok(true));
    assert_eq!(
        other.record_confirmed(&model, unrelated),
        Ok(RecordVisit::Recorded)
    );

    assert_eq!(history.clear_visits(&model), Ok(2));
    assert_eq!(history.clear_visits(&model), Ok(0));
    assert!(history.entries(&model).unwrap().is_empty());
    assert_eq!(other.entries(&model).unwrap(), [unrelated]);
    for retry in [a, b, c, visit(8, 1, 2)] {
        assert_eq!(
            history.record_confirmed(&model, retry),
            Err(HistoryError::DeletedCommit)
        );
    }

    assert_eq!(
        history.record_confirmed(&model, fresh),
        Ok(RecordVisit::Recorded)
    );
    assert_eq!(history.entries(&model).unwrap(), [fresh]);
    assert_eq!(
        history.record_confirmed(&model, overflow),
        Err(HistoryError::Full)
    );
}

#[test]
fn clearing_requires_the_original_regular_opening_and_rejects_without_mutation() {
    let (mut model, events) = setup();
    let before_model = model.clone();
    let mut replay = BrowserState::default();
    for event in events {
        replay.reduce(event).unwrap();
    }
    let mut private = BrowserState::default();
    private
        .dispatch(CreatePrivateProfile {
            id: profile(1),
            name: "Same numeric ID".into(),
        })
        .unwrap();
    let missing = BrowserState::default();
    let mut history =
        HistoryProjection::new(&model, profile(1), NonZeroUsize::new(3).unwrap()).unwrap();
    let [retired, first, last] = [7, 8, 9].map(|id| visit(id, 1, 1));
    for record in [retired, first, last] {
        assert_eq!(
            history.record_confirmed(&model, record),
            Ok(RecordVisit::Recorded)
        );
    }
    assert_eq!(history.delete_visit(&model, retired.id), Ok(true));
    for (state, error) in [
        (&replay, HistoryError::DifferentOpening),
        (&private, HistoryError::PrivateProfile),
        (&missing, HistoryError::ProfileNotFound),
    ] {
        assert_eq!(history.clear_visits(state), Err(error));
        assert_eq!(history.entries(&model).unwrap(), [first, last]);
        assert_eq!(
            history.record_confirmed(&model, retired),
            Err(HistoryError::DeletedCommit)
        );
        assert_eq!(
            history.record_confirmed(&model, visit(10, 1, 1)),
            Err(HistoryError::Full)
        );
    }
    assert_eq!(model, before_model);

    model
        .dispatch(CloseWindow {
            window_id: window(1),
        })
        .unwrap();
    assert_eq!(history.clear_visits(&model.clone()), Ok(2));
    assert!(history.entries(&model).unwrap().is_empty());
}
