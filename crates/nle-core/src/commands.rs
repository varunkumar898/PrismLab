use crate::model::Timeline;

/// Snapshot-based undo/redo history for guaranteed deterministic non-destructive edits.
#[derive(Debug, Clone)]
pub struct UndoStack {
    undo: Vec<Timeline>,
    redo: Vec<Timeline>,
    max_depth: usize,
}

impl Default for UndoStack {
    fn default() -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
            max_depth: 100,
        }
    }
}

impl UndoStack {
    pub fn push(&mut self, snapshot: Timeline) {
        if self.undo.len() >= self.max_depth {
            self.undo.remove(0);
        }
        self.undo.push(snapshot);
        self.redo.clear();
    }

    pub fn undo(&mut self, current: &Timeline) -> Option<Timeline> {
        let prev = self.undo.pop()?;
        self.redo.push(current.clone());
        Some(prev)
    }

    pub fn redo(&mut self, current: &Timeline) -> Option<Timeline> {
        let next = self.redo.pop()?;
        self.undo.push(current.clone());
        Some(next)
    }

    #[must_use]
    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }

    #[must_use]
    pub fn redo_len(&self) -> usize {
        self.redo.len()
    }
}
