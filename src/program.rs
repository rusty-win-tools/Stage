use crate::compose::Surface;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Mode {
    #[default]
    Closed,
    Blank,
    Live,
    Frozen,
}

#[derive(Clone, Copy, Default)]
pub struct Status {
    pub mode: Mode,
    pub freeze_key: bool,
    pub blank_key: bool,
    pub paint_error: bool,
    pub ticket: isize,
}

#[derive(Clone, Copy)]
pub enum Control {
    Open,
    GoLive(isize),
    Freeze,
    Blank,
    Close,
}

#[derive(Default)]
pub struct Program {
    pub status: Status,
    revision: u64,
    next: Option<Arc<Surface>>,
    presented: Option<Arc<Surface>>,
}

impl Program {
    pub fn command(&mut self, command: Control) {
        let status = &mut self.status;
        // Invalidate pending Go live clicks when a newer privacy action wins the race.
        match (status.mode, command) {
            (Mode::Closed, Control::Open) => status.mode = Mode::Blank,
            (Mode::Closed, _) => return,
            (_, Control::Close) => status.mode = Mode::Closed,
            (_, Control::Blank) => status.mode = Mode::Blank,
            (Mode::Live | Mode::Frozen, Control::Freeze) => status.mode = Mode::Frozen,
            (Mode::Blank | Mode::Frozen, Control::GoLive(ticket)) if ticket == status.ticket => {
                status.mode = Mode::Live;
                status.paint_error = false;
            }
            _ => return,
        }
        status.ticket = status.ticket.wrapping_add(1);
        if matches!(status.mode, Mode::Closed | Mode::Blank) {
            self.presented = None;
        }
    }

    pub fn revise(&mut self, revision: u64) -> bool {
        self.revision = revision;
        self.next = None;
        if self.status.mode == Mode::Live {
            self.presented = None;
            true
        } else {
            false
        }
    }

    pub fn offer(&mut self, revision: u64, image: Arc<Surface>) -> bool {
        if self.revision != revision {
            return false;
        }
        self.next = Some(image);
        self.status.mode == Mode::Live
    }

    pub fn present(&mut self) -> Option<Arc<Surface>> {
        match self.status.mode {
            Mode::Live => self.presented = self.next.clone(),
            Mode::Frozen => {}
            Mode::Blank | Mode::Closed => return None,
        }
        self.presented.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(color: u32) -> Arc<Surface> {
        Arc::new(Surface {
            size: [1, 1],
            bgra: vec![color],
        })
    }

    #[test]
    fn freeze_keeps_last_presented_buffer_not_next_queued_frame() {
        let mut program = Program::default();
        program.offer(0, solid(1));
        program.command(Control::Open);
        assert!(program.present().is_none());
        program.command(Control::GoLive(program.status.ticket));
        assert_eq!(program.present().unwrap().bgra, [1]);
        program.offer(0, solid(2));
        program.command(Control::Freeze);
        program.revise(1);
        program.offer(1, solid(3));
        assert_eq!(program.present().unwrap().bgra, [1]);
        program.command(Control::GoLive(program.status.ticket));
        assert_eq!(program.present().unwrap().bgra, [3]);
    }

    #[test]
    fn blank_beats_stale_live_clicks_hotkeys_and_reopen() {
        let mut program = Program::default();
        program.command(Control::Open);
        let old = Control::GoLive(program.status.ticket);
        program.command(Control::Blank);
        program.command(old);
        program.command(Control::Freeze);
        program.offer(0, solid(9));
        assert!(program.present().is_none());
        program.command(Control::GoLive(program.status.ticket));
        assert!(program.present().is_some());
        program.command(Control::Freeze);
        program.command(Control::Blank);
        assert!(program.present().is_none());
        program.command(Control::Close);
        program.command(Control::Open);
        assert_eq!(program.status.mode, Mode::Blank);
        assert!(program.present().is_none());
    }

    #[test]
    fn newly_masked_layout_cannot_show_delayed_unmasked_output() {
        let mut program = Program::default();
        program.command(Control::Open);
        program.command(Control::GoLive(program.status.ticket));
        program.offer(0, solid(1));
        assert!(program.present().is_some());
        assert!(program.revise(1));
        assert!(!program.offer(0, solid(2)));
        assert!(program.present().is_none());
        assert!(program.offer(1, solid(3)));
        assert_eq!(program.present().unwrap().bgra, [3]);
    }
}
