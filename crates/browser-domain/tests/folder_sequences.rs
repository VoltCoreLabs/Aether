use std::collections::BTreeMap;

use browser_domain::{
    BrowserCommand::{
        self, CreateFolder, CreateProfile, CreateWorkspace, MoveFolder, RemoveEmptyFolder,
        ReorderFolder,
    },
    BrowserError::{
        self, DuplicateFolderId, FolderCycle, FolderNotEmpty, FolderParentMismatch,
        FolderWorkspaceMismatch,
    },
    BrowserState, FolderId, ProfileId, WorkspaceId,
};

const LEFT: u64 = 10;
const RIGHT: u64 = 20;
const CHILD: u64 = 30;
const PEER: u64 = 40;
const OTHER: u64 = 90;

fn id(value: u64) -> FolderId {
    FolderId::new(value).unwrap()
}

fn workspace(value: u64) -> WorkspaceId {
    WorkspaceId::new(value).unwrap()
}

fn profile(value: u64) -> ProfileId {
    ProfileId::new(value).unwrap()
}

#[derive(Clone, Copy, Debug)]
enum Edit {
    Create(u64, Option<u64>),
    Move(u64, Option<u64>),
    Order(u64, Option<u64>, Option<u64>),
    Remove(u64),
}

impl Edit {
    fn command(self, owner: u64, space: u64) -> BrowserCommand {
        let profile_id = profile(owner);
        let workspace_id = workspace(space);
        match self {
            Self::Create(folder, parent) => CreateFolder {
                id: id(folder),
                profile_id,
                workspace_id,
                parent: parent.map(id),
                name: "Folder".into(),
            },
            Self::Move(folder, parent) => MoveFolder {
                id: id(folder),
                profile_id,
                workspace_id,
                parent: parent.map(id),
            },
            Self::Order(folder, parent, before) => ReorderFolder {
                id: id(folder),
                profile_id,
                workspace_id,
                parent: parent.map(id),
                before: before.map(id),
            },
            Self::Remove(folder) => RemoveEmptyFolder {
                id: id(folder),
                profile_id,
                workspace_id,
            },
        }
    }
}

struct Sequence {
    state: BrowserState,
    replay: BrowserState,
}

impl Sequence {
    fn new() -> Self {
        let mut sequence = Self {
            state: BrowserState::default(),
            replay: BrowserState::default(),
        };
        for owner in [1, 2] {
            sequence.accept(CreateProfile {
                id: profile(owner),
                name: "Profile".into(),
            });
            sequence.accept(CreateWorkspace {
                id: workspace(owner),
                profile_id: profile(owner),
                name: "Workspace".into(),
            });
        }
        sequence.accept(Edit::Create(OTHER, None).command(2, 2));
        sequence
    }

    fn accept(&mut self, command: BrowserCommand) {
        for event in self
            .state
            .dispatch(command.clone())
            .unwrap_or_else(|error| panic!("{command:?}: {error:?}"))
        {
            self.replay.reduce(event).unwrap();
        }
        assert_eq!(self.state, self.replay, "{command:?}");
    }

    fn reject(&mut self, edit: Edit, error: BrowserError) {
        let before = self.state.clone();
        assert_eq!(
            self.state.dispatch(edit.command(1, 1)),
            Err(error),
            "{edit:?}"
        );
        assert_eq!(self.state, before, "{edit:?}");
        assert_eq!(self.state, self.replay, "{edit:?}");
    }

    // The scenario provides ordered edges, not a second reducer. Check both
    // projections: sibling lists and all parent links, including reachability.
    fn check(&self, roots: &[u64], left: &[u64], right: &[u64]) {
        let space = workspace(1);
        let mut expected = BTreeMap::new();
        for (parent, children) in [(None, roots), (Some(LEFT), left), (Some(RIGHT), right)] {
            let parent = parent.map(id);
            let children = children.iter().copied().map(id).collect::<Vec<_>>();
            assert_eq!(
                self.state.folder_children(space, parent),
                children,
                "parent {parent:?}"
            );
            for child in children {
                assert!(expected.insert(child, parent).is_none());
            }
        }
        for leaf in [CHILD, PEER, OTHER] {
            assert!(self.state.folder_children(space, Some(id(leaf))).is_empty());
        }
        let actual: BTreeMap<_, _> = self
            .state
            .workspace_folders(space)
            .map(|(folder, node)| (folder, node.parent()))
            .collect();
        assert_eq!(actual, expected);
        let foreign = workspace(2);
        assert_eq!(self.state.folder_children(foreign, None), &[id(OTHER)]);
        let other_folders: Vec<_> = self
            .state
            .workspace_folders(foreign)
            .map(|(folder, node)| (folder, node.parent(), node.name()))
            .collect();
        assert_eq!(other_folders, [(id(OTHER), None, "Folder")]);
    }

    fn edit(&mut self, edit: Edit, roots: &[u64], left: &[u64], right: &[u64]) {
        self.accept(edit.command(1, 1));
        self.check(roots, left, right);
    }
}

#[test]
fn mixed_folder_edits_preserve_order_ownership_and_replay() {
    use Edit::{Create, Move, Order, Remove};

    // Both initial root orders, either interleaving of reorder/reparent, and
    // both leaf removal orders: eight fixed cases, no random input or new deps.
    for initial in [[LEFT, RIGHT], [RIGHT, LEFT]] {
        for move_first in [false, true] {
            for leaves in [[CHILD, PEER], [PEER, CHILD]] {
                let mut sequence = Sequence::new();
                sequence.edit(Create(initial[0], None), &initial[..1], &[], &[]);
                sequence.edit(Create(initial[1], None), &initial, &[], &[]);
                sequence.edit(Create(CHILD, Some(LEFT)), &initial, &[CHILD], &[]);
                sequence.edit(Create(PEER, Some(RIGHT)), &initial, &[CHILD], &[PEER]);

                let order_roots = Order(RIGHT, None, Some(LEFT));
                let move_child = Move(CHILD, Some(RIGHT));
                let roots = [RIGHT, LEFT];
                if move_first {
                    sequence.edit(move_child, &initial, &[], &[PEER, CHILD]);
                    sequence.edit(order_roots, &roots, &[], &[PEER, CHILD]);
                } else {
                    sequence.edit(order_roots, &roots, &[CHILD], &[PEER]);
                    sequence.edit(move_child, &roots, &[], &[PEER, CHILD]);
                }
                sequence.edit(
                    Order(CHILD, Some(RIGHT), Some(PEER)),
                    &roots,
                    &[],
                    &[CHILD, PEER],
                );
                sequence.reject(Move(RIGHT, Some(CHILD)), FolderCycle);
                sequence.reject(Move(CHILD, Some(OTHER)), FolderWorkspaceMismatch);
                sequence.reject(Order(CHILD, Some(LEFT), None), FolderParentMismatch);
                sequence.reject(Remove(RIGHT), FolderNotEmpty);
                sequence.edit(Remove(LEFT), &[RIGHT], &[], &[CHILD, PEER]);
                sequence.reject(Create(LEFT, None), DuplicateFolderId);

                sequence.edit(Remove(leaves[0]), &[RIGHT], &[], &leaves[1..]);
                sequence.reject(Create(leaves[0], Some(RIGHT)), DuplicateFolderId);
                sequence.edit(Remove(leaves[1]), &[RIGHT], &[], &[]);
                sequence.edit(Remove(RIGHT), &[], &[], &[]);
                sequence.reject(Create(RIGHT, None), DuplicateFolderId);
            }
        }
    }
}
