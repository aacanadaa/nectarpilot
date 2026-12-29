use crate::error::PlatformError;
use crate::{CaptureBackend, InputAction, InputBackend, MouseButton};
use nectarpilot_vision::{demo_scene, RgbFrame};

/// Capture backend that returns a fixed frame. Useful for tests and dry runs.
#[derive(Debug, Clone)]
pub struct StaticCapture {
    name: &'static str,
    frame: RgbFrame,
}

impl StaticCapture {
    pub fn new(name: &'static str, frame: RgbFrame) -> Self {
        Self { name, frame }
    }

    pub fn demo() -> Self {
        Self::new("mock-demo", demo_scene(0))
    }
}

impl CaptureBackend for StaticCapture {
    fn name(&self) -> &'static str {
        self.name
    }

    fn capture(&mut self) -> Result<RgbFrame, PlatformError> {
        Ok(self.frame.clone())
    }
}

/// Input backend that only records actions. It never touches the OS and is the
/// required backend for dry-run mode and CI tests.
#[derive(Debug, Clone)]
pub struct DryRunInput {
    actions: Vec<InputAction>,
    max_actions: usize,
}

impl Default for DryRunInput {
    fn default() -> Self {
        Self::new(10_000)
    }
}

impl DryRunInput {
    pub fn new(max_actions: usize) -> Self {
        Self {
            actions: Vec::new(),
            max_actions,
        }
    }

    pub fn actions(&self) -> &[InputAction] {
        &self.actions
    }

    pub fn len(&self) -> usize {
        self.actions.len()
    }

    pub fn is_empty(&self) -> bool {
        self.actions.is_empty()
    }

    pub fn into_actions(self) -> Vec<InputAction> {
        self.actions
    }

    fn record(&mut self, action: InputAction) -> Result<(), PlatformError> {
        if self.actions.len() >= self.max_actions {
            return Err(PlatformError::Input(
                "dry-run action budget exceeded".to_owned(),
            ));
        }
        self.actions.push(action);
        Ok(())
    }
}

impl InputBackend for DryRunInput {
    fn name(&self) -> &'static str {
        "dry-run"
    }

    fn move_to(&mut self, x: f32, y: f32) -> Result<(), PlatformError> {
        self.record(InputAction::MoveTo { x, y })
    }

    fn click(&mut self, button: MouseButton) -> Result<(), PlatformError> {
        self.record(InputAction::Click(button))
    }

    fn key_down(&mut self, key: &str) -> Result<(), PlatformError> {
        self.record(InputAction::KeyDown(key.to_owned()))
    }

    fn key_up(&mut self, key: &str) -> Result<(), PlatformError> {
        self.record(InputAction::KeyUp(key.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CaptureBackend;

    #[test]
    fn static_capture_returns_frame() {
        let mut capture = StaticCapture::demo();
        let frame = capture.capture().unwrap();
        assert_eq!(frame.width(), nectarpilot_vision::DEMO_WIDTH);
    }

    #[test]
    fn dry_run_records_actions_and_enforces_budget() {
        let mut input = DryRunInput::new(2);
        input.move_to(10.0, 20.0).unwrap();
        input.key_down("w").unwrap();
        assert_eq!(input.len(), 2);
        assert!(input.key_up("w").is_err());
        assert_eq!(input.actions()[0], InputAction::MoveTo { x: 10.0, y: 20.0 });
    }
}
