use crate::gesture::Action;
use evdev::uinput::VirtualDevice;
use evdev::{AttributeSet, BusType, InputId, KeyCode, KeyEvent};
use std::io::{self, Write};

const NAME: &str = "ASUS Touchpad Gestures virtual keyboard";
const ACTION_KEYS: [(Action, &[KeyCode]); 8] = [
    (Action::VolumeUp, &[KeyCode::KEY_VOLUMEUP]),
    (Action::VolumeDown, &[KeyCode::KEY_VOLUMEDOWN]),
    (Action::BrightnessUp, &[KeyCode::KEY_BRIGHTNESSUP]),
    (Action::BrightnessDown, &[KeyCode::KEY_BRIGHTNESSDOWN]),
    (Action::SeekForward, &[KeyCode::KEY_FASTFORWARD]),
    (Action::SeekBack, &[KeyCode::KEY_REWIND]),
    (
        Action::QuickSettings,
        &[KeyCode::KEY_LEFTMETA, KeyCode::KEY_S],
    ),
    (
        Action::Notifications,
        &[KeyCode::KEY_LEFTMETA, KeyCode::KEY_V],
    ),
];

pub trait KeyOutput {
    fn set_key(&mut self, key: KeyCode, pressed: bool) -> io::Result<()>;
}

impl KeyOutput for VirtualDevice {
    fn set_key(&mut self, key: KeyCode, pressed: bool) -> io::Result<()> {
        self.emit(&[*KeyEvent::new(key, i32::from(pressed))])
    }
}

pub struct Keyboard<T: KeyOutput> {
    output: T,
    pressed: Vec<KeyCode>,
}

impl Keyboard<VirtualDevice> {
    pub fn create() -> io::Result<Self> {
        let mut keys = AttributeSet::new();
        for &key in ACTION_KEYS.iter().flat_map(|(_, keys)| keys.iter()) {
            keys.insert(key);
        }
        let output = VirtualDevice::builder()?
            .name(NAME)
            .input_id(InputId::new(BusType::BUS_VIRTUAL, 0, 0, 1))
            .with_keys(&keys)?
            .build()?;
        Ok(Self::new(output))
    }
}

impl<T: KeyOutput> Keyboard<T> {
    fn new(output: T) -> Self {
        Self {
            output,
            pressed: Vec::with_capacity(2),
        }
    }

    pub fn send(&mut self, action: Action) -> io::Result<()> {
        self.release_keys()?;
        let keys = ACTION_KEYS
            .iter()
            .find(|(candidate, _)| *candidate == action)
            .unwrap()
            .1;
        let press_result = keys.iter().try_for_each(|&key| {
            // The key event may have been written even if SYN_REPORT fails.
            self.pressed.push(key);
            self.output.set_key(key, true)
        });
        let release_result = self.release_keys();
        press_result.and(release_result)
    }

    fn release_keys(&mut self) -> io::Result<()> {
        let mut first_error = None;
        for index in (0..self.pressed.len()).rev() {
            match self.output.set_key(self.pressed[index], false) {
                Ok(()) => {
                    self.pressed.remove(index);
                }
                Err(error) => {
                    first_error.get_or_insert(error);
                }
            }
        }
        first_error.map_or(Ok(()), Err)
    }
}

impl<T: KeyOutput> Drop for Keyboard<T> {
    fn drop(&mut self) {
        if let Err(error) = self.release_keys() {
            eprintln!("No se pudieron soltar todas las teclas virtuales: {error}");
        }
    }
}

pub enum Output {
    DryRun,
    Virtual(Keyboard<VirtualDevice>),
}

impl Output {
    pub fn send(&mut self, action: Action) -> io::Result<()> {
        match self {
            Self::DryRun => writeln!(io::stdout().lock(), "{action:?}"),
            Self::Virtual(keyboard) => keyboard.send(action),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct Mock<'a> {
        calls: &'a RefCell<Vec<(KeyCode, bool)>>,
        failures: &'a [usize],
    }

    impl KeyOutput for Mock<'_> {
        fn set_key(&mut self, key: KeyCode, pressed: bool) -> io::Result<()> {
            let mut calls = self.calls.borrow_mut();
            calls.push((key, pressed));
            if self.failures.contains(&calls.len()) {
                Err(io::Error::other("error simulado"))
            } else {
                Ok(())
            }
        }
    }

    #[test]
    fn emits_the_expected_keys_for_every_action() {
        for (action, keys) in [
            (Action::VolumeUp, &[KeyCode::KEY_VOLUMEUP][..]),
            (Action::VolumeDown, &[KeyCode::KEY_VOLUMEDOWN][..]),
            (Action::BrightnessUp, &[KeyCode::KEY_BRIGHTNESSUP][..]),
            (Action::BrightnessDown, &[KeyCode::KEY_BRIGHTNESSDOWN][..]),
            (Action::SeekForward, &[KeyCode::KEY_FASTFORWARD][..]),
            (Action::SeekBack, &[KeyCode::KEY_REWIND][..]),
            (Action::QuickSettings, &[KeyCode::KEY_LEFTMETA, KeyCode::KEY_S][..]),
            (Action::Notifications, &[KeyCode::KEY_LEFTMETA, KeyCode::KEY_V][..]),
        ] {
            let calls = RefCell::new(Vec::new());
            let mut keyboard = Keyboard::new(Mock {
                calls: &calls,
                failures: &[],
            });
            keyboard.send(action).unwrap();
            let expected: Vec<_> = keys
                .iter()
                .map(|&key| (key, true))
                .chain(keys.iter().rev().map(|&key| (key, false)))
                .collect();
            assert_eq!(*calls.borrow(), expected);
            assert!(keyboard.pressed.is_empty());
        }
    }

    #[test]
    fn releases_every_attempted_press_even_when_press_failed() {
        let calls = RefCell::new(Vec::new());
        let mut keyboard = Keyboard::new(Mock {
            calls: &calls,
            failures: &[2],
        });
        assert!(keyboard.send(Action::QuickSettings).is_err());
        assert_eq!(
            *calls.borrow(),
            [
                (KeyCode::KEY_LEFTMETA, true),
                (KeyCode::KEY_S, true),
                (KeyCode::KEY_S, false),
                (KeyCode::KEY_LEFTMETA, false),
            ]
        );
    }

    #[test]
    fn a_failed_release_does_not_block_other_releases_and_is_retried_on_drop() {
        let calls = RefCell::new(Vec::new());
        {
            let mut keyboard = Keyboard::new(Mock {
                calls: &calls,
                failures: &[3],
            });
            assert!(keyboard.send(Action::Notifications).is_err());
            assert_eq!(keyboard.pressed, [KeyCode::KEY_V]);
        }
        assert_eq!(
            *calls.borrow(),
            [
                (KeyCode::KEY_LEFTMETA, true),
                (KeyCode::KEY_V, true),
                (KeyCode::KEY_V, false),
                (KeyCode::KEY_LEFTMETA, false),
                (KeyCode::KEY_V, false),
            ]
        );
    }
}
