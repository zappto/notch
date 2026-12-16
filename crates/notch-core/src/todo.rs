//! A small personal task list (`poni-core/todo.rs`).
//!
//! Open tasks keep their entry order; done tasks sink to the bottom, newest
//! completion first, and only today's done tasks are listed. A completed
//! session is what the footer counts.

pub const MAX_TASK_LEN: usize = 200;
pub const MAX_TASKS: usize = 200;

#[derive(Clone, Debug, PartialEq)]
pub struct Task {
    pub id: u64,
    pub text: String,
    pub done: bool,
    pub created_unix: i64,
    pub done_unix: Option<i64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TaskList {
    pub tasks: Vec<Task>,
    pub next_id: u64,
}

impl Default for TaskList {
    fn default() -> Self {
        Self {
            tasks: Vec::new(),
            next_id: 1,
        }
    }
}

impl TaskList {
    /// Add a task; its id, or `None` for blank text or a full list.
    pub fn add(&mut self, text: &str, now_unix: i64) -> Option<u64> {
        let text: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if text.is_empty() || self.tasks.len() >= MAX_TASKS {
            return None;
        }
        let text: String = text.chars().take(MAX_TASK_LEN).collect();
        let id = self.next_id.max(1);
        if id == u64::MAX {
            return None;
        }
        self.next_id = id + 1;
        self.tasks.push(Task {
            id,
            text,
            done: false,
            created_unix: now_unix,
            done_unix: None,
        });
        Some(id)
    }

    pub fn toggle(&mut self, id: u64, now_unix: i64) -> bool {
        if let Some(task) = self.tasks.iter_mut().find(|t| t.id == id) {
            task.done = !task.done;
            task.done_unix = if task.done { Some(now_unix) } else { None };
            true
        } else {
            false
        }
    }

    pub fn remove(&mut self, id: u64) -> bool {
        let before = self.tasks.len();
        self.tasks.retain(|t| t.id != id);
        self.tasks.len() != before
    }

    pub fn clear_done(&mut self) -> usize {
        let before = self.tasks.len();
        self.tasks.retain(|t| !t.done);
        before - self.tasks.len()
    }

    pub fn make_room(&mut self, day_start_unix: i64) -> usize {
        if self.tasks.len() < MAX_TASKS {
            return 0;
        }
        let before = self.tasks.len();
        self.tasks
            .retain(|t| !t.done || t.done_unix.is_some_and(|d| d >= day_start_unix));
        before - self.tasks.len()
    }

    pub fn open_count(&self) -> usize {
        self.tasks.iter().filter(|t| !t.done).count()
    }

    /// Tasks completed at or after `day_start_unix`.
    pub fn done_since(&self, day_start_unix: i64) -> usize {
        self.tasks
            .iter()
            .filter(|t| t.done && t.done_unix.is_some_and(|d| d >= day_start_unix))
            .count()
    }

    /// "done today / (open + done today)" — e.g. 1/3.
    pub fn today_progress(&self, day_start_unix: i64) -> (usize, usize) {
        let done = self.done_since(day_start_unix);
        (done, done + self.open_count())
    }

    /// Display order: open tasks first (oldest first), then today's done.
    pub fn display_order(&self, day_start_unix: i64) -> Vec<&Task> {
        let mut open: Vec<&Task> = self.tasks.iter().filter(|t| !t.done).collect();
        let mut done: Vec<&Task> = self
            .tasks
            .iter()
            .filter(|t| t.done && t.done_unix.is_some_and(|d| d >= day_start_unix))
            .collect();
        open.sort_by_key(|t| (t.created_unix, t.id));
        done.sort_by_key(|t| std::cmp::Reverse(t.done_unix));
        open.extend(done);
        open
    }

    /// Put removed tasks back (Undo), skipping ids already present and a
    /// list that filled up meanwhile.
    pub fn restore(&mut self, tasks: Vec<Task>) -> Vec<u64> {
        let mut restored = Vec::new();
        for task in tasks {
            if self.tasks.len() >= MAX_TASKS {
                break;
            }
            if self.tasks.iter().any(|t| t.id == task.id) {
                continue;
            }
            self.next_id = self.next_id.max(task.id.saturating_add(1));
            restored.push(task.id);
            self.tasks.push(task);
        }
        restored
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_toggle_remove() {
        let mut list = TaskList::default();
        assert_eq!(list.add("   ", 0), None);
        let a = list.add("  buy   milk ", 10).unwrap();
        let b = list.add("ship poni", 20).unwrap();
        assert_eq!(list.tasks[0].text, "buy milk");
        assert!(list.toggle(a, 100));
        assert_eq!(list.today_progress(50), (1, 2));
        assert_eq!(list.today_progress(200), (0, 1));
        let order: Vec<u64> = list.display_order(50).iter().map(|t| t.id).collect();
        assert_eq!(order, vec![b, a]);
        assert_eq!(list.clear_done(), 1);
        assert!(list.remove(b));
        assert!(!list.remove(b));
    }

    #[test]
    fn long_text_is_cut() {
        let mut list = TaskList::default();
        let id = list.add(&"x".repeat(500), 0).unwrap();
        assert_eq!(
            list.tasks.iter().find(|t| t.id == id).unwrap().text.len(),
            MAX_TASK_LEN
        );
    }

    #[test]
    fn a_new_id_never_zero() {
        let mut list = TaskList {
            tasks: vec![],
            next_id: 0,
        };
        assert_eq!(list.add("a", 0), Some(1));
        assert_eq!(list.add("b", 0), Some(2));
    }

    #[test]
    fn a_full_list_drops_done_tasks_from_earlier_days() {
        let mut list = TaskList::default();
        for i in 0..MAX_TASKS - 1 {
            let id = list.add(&format!("old {i}"), i as i64).unwrap();
            list.toggle(id, 1);
        }
        let fresh = list.add("today", 999).unwrap();
        list.toggle(fresh, 5000);
        let freed = list.make_room(1000);
        assert_eq!(freed, MAX_TASKS - 1);
        assert_eq!(list.tasks.len(), 1);
        assert_eq!(list.tasks[0].id, fresh);
        assert_eq!(list.make_room(1000), 0);
    }

    #[test]
    fn undo_restores_without_duplicates() {
        let mut list = TaskList::default();
        let a = list.add("a", 1).unwrap();
        let b = list.add("b", 2).unwrap();
        let removed: Vec<Task> = list.tasks.iter().filter(|t| t.id == a).cloned().collect();
        list.remove(a);
        list.restore(removed);
        assert_eq!(list.tasks.len(), 2);
        let order: Vec<u64> = list.display_order(0).iter().map(|t| t.id).collect();
        assert_eq!(order, vec![a, b]);
        // An id already there is not added twice.
        let dup: Vec<Task> = list.tasks.iter().filter(|t| t.id == b).cloned().collect();
        list.restore(dup);
        assert_eq!(list.tasks.len(), 2);
        assert_eq!(list.next_id, b + 1);
    }
}
