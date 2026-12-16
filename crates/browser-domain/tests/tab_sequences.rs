use browser_domain::{BrowserCommand::*, BrowserState, ProfileId, TabId, WindowId, WorkspaceId};
use std::collections::{HashMap, VecDeque};

#[derive(Default)]
struct Expected {
    strip: Vec<TabId>,
    last_used: HashMap<TabId, usize>,
    closed: VecDeque<TabId>, // oldest first
}

impl Expected {
    fn active(&self) -> Option<TabId> {
        self.last_used
            .iter()
            .max_by_key(|(_, time)| *time)
            .map(|(&id, _)| id)
    }

    fn check(&self, state: &BrowserState, id: WindowId, step: usize) {
        let window = state.window(id).unwrap();
        assert_eq!(window.tabs(), self.strip, "strip at {step} in {id:?}");
        assert_eq!(
            window.active_tab(),
            self.active(),
            "fallback at {step} in {id:?}"
        );
        let mut recent = self.strip.clone();
        recent.sort_unstable_by_key(|tab| std::cmp::Reverse(self.last_used[tab]));
        assert!(
            window.tabs_by_recency().eq(recent),
            "recency at {step} in {id:?}"
        );
        assert!(
            window.recently_closed().iter().eq(self.closed.iter().rev()),
            "closed history at {step} in {id:?}"
        );
        for &tab in &self.strip {
            assert_eq!(state.tab(tab).unwrap().window_id(), id);
        }
        for &tab in &self.closed {
            assert!(state.tab(tab).is_none());
        }
    }
}

#[test]
fn mixed_tab_sequences_match_an_independent_clock_and_replay_from_empty() {
    let ids = [1, 2].map(|n| WindowId::new(n).unwrap());
    let mut state = BrowserState::default();
    let mut log = Vec::new();
    for id in ids {
        let profile_id = ProfileId::new(id.get()).unwrap();
        let workspace_id = WorkspaceId::new(id.get()).unwrap();
        for command in [
            CreateProfile {
                id: profile_id,
                name: "Profile".into(),
            },
            CreateWorkspace {
                id: workspace_id,
                profile_id,
                name: "Space".into(),
            },
        ] {
            log.extend(state.dispatch(command).unwrap());
        }
    }

    let profiles_only = state.clone();
    for id in ids {
        log.extend(
            state
                .dispatch(OpenWindow {
                    id,
                    profile_id: ProfileId::new(id.get()).unwrap(),
                    workspace_id: WorkspaceId::new(id.get()).unwrap(),
                })
                .unwrap(),
        );
    }

    // Fixed seed and arithmetic make every choice reproducible on all targets.
    let mut seed = 0x3a11_ce57_u32;
    let mut pick = |limit: usize| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        ((seed >> 16) as usize) % limit
    };
    let mut expected = [Expected::default(), Expected::default()];
    let mut next = 1;
    for step in 1..=600 {
        // First pass the 20-entry close history limit in both windows.
        let (index, action) = match step {
            1..=48 => (step % 2, 0),
            49..=92 => (step % 2, 2),
            _ => (pick(2), pick(6)),
        };
        let window_id = ids[index];
        let model = &mut expected[index];
        let count = model.strip.len();
        let command = match action {
            4 if !model.closed.is_empty() => {
                let tab_id = model.closed.remove(pick(model.closed.len())).unwrap();
                model.strip.push(tab_id);
                model.last_used.insert(tab_id, step);
                RestoreClosedTab { window_id, tab_id }
            }
            _ if count == 0 || action == 0 => {
                let id = TabId::new(next).unwrap();
                next += 1;
                model.strip.push(id);
                model.last_used.insert(id, step);
                CreateTab { window_id }
            }
            1 => {
                let tab_id = model.strip[pick(count)];
                model.last_used.insert(tab_id, step);
                ActivateTab { window_id, tab_id }
            }
            2 | 3 => {
                let tab_id = if action == 2 {
                    model.active().unwrap()
                } else {
                    model.strip[pick(count)]
                };
                model.strip.retain(|&id| id != tab_id);
                model.last_used.remove(&tab_id);
                model.closed.push_back(tab_id);
                if model.closed.len() > 20 {
                    model.closed.pop_front();
                }
                CloseTab { window_id, tab_id }
            }
            _ => {
                // Remove first, then choose a destination in the shorter list.
                let tab_id = model.strip.remove(pick(count));
                let at = pick(count);
                let before = model.strip.get(at).copied();
                model.strip.insert(at, tab_id);
                MoveTab {
                    window_id,
                    tab_id,
                    before,
                }
            }
        };
        log.extend(state.dispatch(command).unwrap());
        for (window, id) in expected.iter().zip(ids) {
            window.check(&state, id, step);
        }
        if matches!(step, 92 | 600) {
            let mut restored = profiles_only.clone();
            for id in ids {
                let profile = ProfileId::new(id.get()).unwrap();
                let layout = state.profile_layout(profile).unwrap();
                restored
                    .restore_profile_layout(profile, layout.windows())
                    .unwrap();
            }
            for (window, id) in expected.iter().zip(ids) {
                window.check(&restored, id, step);
            }
        }
    }

    let mut replay = BrowserState::default();
    for event in log {
        replay.reduce(event).unwrap();
    }
    assert_eq!(state, replay);
}
