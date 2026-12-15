use sf_protocol::{ActionCommand, MouseButton};

#[derive(Debug, Default)]
pub struct HeldState {
    keys: Vec<String>,
    mouse: Option<MouseButton>,
}

impl HeldState {
    pub fn track(&mut self, cmd: &ActionCommand) {
        match cmd {
            ActionCommand::Hold { key }
                if !self.keys.iter().any(|k| k.eq_ignore_ascii_case(key)) =>
            {
                self.keys.push(key.clone());
            }
            ActionCommand::Release { key } => self.keys.retain(|k| !k.eq_ignore_ascii_case(key)),
            ActionCommand::HoldMouse { button } => self.mouse = Some(*button),
            ActionCommand::ReleaseMouse => self.mouse = None,
            _ => {}
        }
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty() && self.mouse.is_none()
    }

    pub fn held_keys(&self) -> &[String] {
        &self.keys
    }

    pub fn held_mouse(&self) -> Option<MouseButton> {
        self.mouse
    }

    pub fn drain_release_commands(&mut self) -> Vec<ActionCommand> {
        self.mouse
            .take()
            .map(|_| ActionCommand::ReleaseMouse)
            .into_iter()
            .chain(
                self.keys
                    .drain(..)
                    .rev()
                    .map(|key| ActionCommand::Release { key }),
            )
            .collect()
    }
}

#[must_use]
pub struct HeldGuard<'a, F: FnMut(ActionCommand)> {
    state: &'a mut HeldState,
    release: F,
}

impl<'a, F: FnMut(ActionCommand)> HeldGuard<'a, F> {
    pub fn new(state: &'a mut HeldState, release: F) -> Self {
        Self { state, release }
    }

    pub fn track(&mut self, cmd: &ActionCommand) {
        self.state.track(cmd);
    }

    pub fn release_all(&mut self) {
        for cmd in self.state.drain_release_commands() {
            (self.release)(cmd);
        }
    }
}

impl<F: FnMut(ActionCommand)> Drop for HeldGuard<'_, F> {
    fn drop(&mut self) {
        self.release_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ActionCommand::*;

    #[test]
    fn duplicate_holds_and_explicit_releases_are_idempotent() {
        let mut state = HeldState::default();
        for key in ["cmd", "CMD", "x"] {
            state.track(&Hold { key: key.into() });
        }
        state.track(&Release { key: "X".into() });
        state.track(&HoldMouse {
            button: MouseButton::Middle,
        });
        assert_eq!(state.held_mouse(), Some(MouseButton::Middle));
        state.track(&ReleaseMouse);
        assert_eq!(
            state.drain_release_commands(),
            [Release { key: "cmd".into() }]
        );
        assert!(state.drain_release_commands().is_empty());
    }

    #[test]
    fn drop_releases_mouse_before_modifiers_even_on_unwind() {
        let mut state = HeldState::default();
        let mut sent = Vec::new();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut guard = HeldGuard::new(&mut state, |cmd| sent.push(cmd));
            guard.track(&Hold { key: "ctrl".into() });
            guard.track(&Hold {
                key: "shift".into(),
            });
            guard.track(&HoldMouse {
                button: MouseButton::Right,
            });
            panic!("interrupted");
        }));
        assert!(result.is_err());
        assert!(state.is_empty());
        assert_eq!(
            sent,
            [
                ReleaseMouse,
                Release {
                    key: "shift".into()
                },
                Release { key: "ctrl".into() }
            ]
        );
    }
}
