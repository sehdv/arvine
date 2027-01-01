//! Moving a pane to a side of another pane, or swapping two, inside one workspace.
//! A pane's terminal belongs to its id, so nothing is restarted.

use crate::workspace::{
    h_split, PaneId, RemoveOutcome, SplitAxis, SplitNode, WorkspaceId, WorkspaceManager,
    MAX_VERTICAL_STACK,
};

/// The side of the target pane that a moved pane goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Above,
    Below,
}

impl WorkspaceManager {
    /// What `place_pane` would answer, without changing anything.
    pub fn can_place(
        &self,
        ws_id: WorkspaceId,
        pane: PaneId,
        target: PaneId,
        side: Side,
    ) -> Result<bool, String> {
        Ok(self.placed(ws_id, pane, target, side)?.is_some())
    }

    /// Moves `pane` to `side` of `target`: Left and Right make a full-height column
    /// beside the target's column, Above and Below stack in it. False: nothing to change.
    pub fn place_pane(
        &mut self,
        ws_id: WorkspaceId,
        pane: PaneId,
        target: PaneId,
        side: Side,
    ) -> Result<bool, String> {
        let Some(layout) = self.placed(ws_id, pane, target, side)? else {
            return Ok(false);
        };
        self.rearrange(ws_id, layout, pane);
        Ok(true)
    }

    /// Lets two panes trade places; every split keeps its size. `a` becomes active.
    pub fn swap_panes(&mut self, ws_id: WorkspaceId, a: PaneId, b: PaneId) -> Result<bool, String> {
        let mut layout = self.layout_holding(ws_id, [a, b])?.clone();
        if a == b {
            return Ok(false);
        }
        swap_leaves(&mut layout, a, b);
        self.rearrange(ws_id, layout, a);
        Ok(true)
    }

    fn layout_holding(&self, ws_id: WorkspaceId, ids: [PaneId; 2]) -> Result<&SplitNode, String> {
        let Some(ws) = self.workspace(ws_id) else {
            return Err(format!("workspace {ws_id} not found"));
        };
        if let Some(id) = ids.into_iter().find(|id| !ws.panes.contains_key(id)) {
            return Err(format!("pane {id} not found in workspace {ws_id}"));
        }
        Ok(&ws.layout)
    }

    /// The layout after the move, or None when the panes would stay where they are.
    fn placed(
        &self,
        ws_id: WorkspaceId,
        pane: PaneId,
        target: PaneId,
        side: Side,
    ) -> Result<Option<SplitNode>, String> {
        let old = self.layout_holding(ws_id, [pane, target])?;
        if pane == target {
            return Ok(None);
        }
        let mut new = old.clone();
        if !matches!(new.remove_leaf(pane), RemoveOutcome::Collapsed) || !new.contains(target) {
            return Err(format!("pane {pane} or {target} missing from layout"));
        }
        let column = column_of(&mut new, target);
        match side {
            Side::Left | Side::Right => {
                let rest = std::mem::replace(column, SplitNode::Leaf(pane));
                *column = if side == Side::Left {
                    h_split(SplitNode::Leaf(pane), rest)
                } else {
                    h_split(rest, SplitNode::Leaf(pane))
                };
            }
            Side::Above | Side::Below => {
                if column.stack_height_if_split_down(target) > MAX_VERTICAL_STACK {
                    return Err(format!(
                        "cannot stack more than {MAX_VERTICAL_STACK} panes vertically"
                    ));
                }
                column.split_leaf(target, pane, SplitAxis::Vertical);
                if side == Side::Above {
                    swap_leaves(column, target, pane);
                }
            }
        }
        Ok((arrangement(old, None) != arrangement(&new, None)).then_some(new))
    }

    fn rearrange(&mut self, ws_id: WorkspaceId, layout: SplitNode, active: PaneId) {
        if let Some(ws) = self.workspace_mut(ws_id) {
            ws.layout = layout;
            ws.active_pane = active;
            ws.follow_active_cwd();
            self.bump();
        }
    }
}

/// The full-height column that holds `target`.
fn column_of(node: &mut SplitNode, target: PaneId) -> &mut SplitNode {
    match node {
        SplitNode::Split {
            axis: SplitAxis::Horizontal,
            first,
            second,
            ..
        } => column_of(
            if first.contains(target) {
                first
            } else {
                second
            },
            target,
        ),
        column => column,
    }
}

fn swap_leaves(node: &mut SplitNode, a: PaneId, b: PaneId) {
    match node {
        SplitNode::Leaf(id) if *id == a => *id = b,
        SplitNode::Leaf(id) if *id == b => *id = a,
        SplitNode::Leaf(_) => {}
        SplitNode::Split { first, second, .. } => {
            swap_leaves(first, a, b);
            swap_leaves(second, a, b);
        }
    }
}

/// Where the panes are, without ratios and without how splits of one axis are nested.
fn arrangement(node: &SplitNode, parent: Option<SplitAxis>) -> String {
    match node {
        SplitNode::Leaf(id) => format!("{id} "),
        SplitNode::Split {
            axis,
            first,
            second,
            ..
        } => {
            let inner = arrangement(first, Some(*axis)) + &arrangement(second, Some(*axis));
            if parent == Some(*axis) {
                inner
            } else {
                format!("{axis:?}({inner})")
            }
        }
    }
}
