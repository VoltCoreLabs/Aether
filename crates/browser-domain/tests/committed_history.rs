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
