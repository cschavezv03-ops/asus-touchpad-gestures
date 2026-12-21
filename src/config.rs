use serde::{Deserialize, Deserializer};
use std::error::Error;
use std::fs;
use std::io;
use std::path::Path;

pub const DEFAULT_PATH: &str = "/etc/asus-touchpad-gestures.toml";

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub device_name: Option<String>,
    pub edge_mm: f64,
    pub top_mm: f64,
    pub corner_mm: f64,
    pub activation_mm: f64,
    pub max_steps_per_frame: usize,
    pub volume: Slide,
    pub brightness: Slide,
    #[serde(deserialize_with = "deserialize_seek")]
    pub seek: Slide,
    pub quick_settings: QuickSettings,
    pub notifications: Notifications,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Slide {
    pub enabled: bool,
    pub invert: bool,
    pub step_mm: f64,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct QuickSettings {
    pub enabled: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Notifications {
    pub enabled: bool,
    pub tap_ms: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            device_name: None,
            edge_mm: 8.0,
            top_mm: 8.0,
            corner_mm: 8.0,
            activation_mm: 6.0,
            max_steps_per_frame: 3,
            volume: Slide::default(),
            brightness: Slide::default(),
            seek: Slide::seek_default(),
            quick_settings: QuickSettings::default(),
            notifications: Notifications::default(),
        }
    }
}

impl Default for Slide {
    fn default() -> Self {
        Self {
            enabled: true,
            invert: false,
            step_mm: 5.0,
        }
    }
}

impl Slide {
    fn seek_default() -> Self {
        Self {
            step_mm: 12.0,
            ..Self::default()
        }
    }
}

impl Default for QuickSettings {
    fn default() -> Self {
        Self { enabled: true }
    }
}

impl Default for Notifications {
    fn default() -> Self {
        Self {
            enabled: true,
            tap_ms: 250,
        }
    }
}

fn deserialize_seek<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Slide, D::Error> {
    #[derive(Deserialize)]
    #[serde(default, deny_unknown_fields)]
    struct Seek {
        enabled: bool,
        invert: bool,
        step_mm: f64,
    }

    impl Default for Seek {
        fn default() -> Self {
            let Slide {
                enabled,
                invert,
                step_mm,
            } = Slide::seek_default();
            Self {
                enabled,
                invert,
                step_mm,
            }
        }
    }

    let Seek {
        enabled,
        invert,
        step_mm,
    } = Seek::deserialize(deserializer)?;
    Ok(Slide {
        enabled,
        invert,
        step_mm,
    })
}

impl Config {
    pub fn load(path: &Path, optional: bool) -> Result<Self, Box<dyn Error>> {
        let result = match fs::read_to_string(path) {
            Ok(contents) => Self::parse(&contents),
            Err(error) if optional && error.kind() == io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(error) => Err(error.into()),
        };
        result.map_err(|error| format!("{}: {error}", path.display()).into())
    }

    fn parse(contents: &str) -> Result<Self, Box<dyn Error>> {
        let config: Self = toml::from_str(contents)?;
        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> Result<(), Box<dyn Error>> {
        if let Some(name) = &self.device_name {
            if name.trim().is_empty() || name.chars().any(char::is_control) {
                return Err("device_name debe contener texto sin caracteres de control".into());
            }
        }
        for (field, value, min, max) in [
            ("edge_mm", self.edge_mm, 0.5, 8.0),
            ("top_mm", self.top_mm, 0.5, 20.0),
            ("corner_mm", self.corner_mm, 0.5, 8.0),
            ("activation_mm", self.activation_mm, 1.0, 20.0),
            ("volume.step_mm", self.volume.step_mm, 0.5, 50.0),
            ("brightness.step_mm", self.brightness.step_mm, 0.5, 50.0),
            ("seek.step_mm", self.seek.step_mm, 0.5, 50.0),
        ] {
            if !(min..=max).contains(&value) {
                return Err(format!("{field} debe ser finito y estar entre {min} y {max}").into());
            }
        }
        if !(1..=10).contains(&self.max_steps_per_frame) {
            return Err("max_steps_per_frame debe estar entre 1 y 10".into());
        }
        if !(50..=700).contains(&self.notifications.tap_ms) {
            return Err("notifications.tap_ms debe estar entre 50 y 700".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_and_packaged_config_equal_defaults() {
        for contents in ["", include_str!("../packaging/config.toml")] {
            assert_eq!(Config::parse(contents).unwrap(), Config::default());
        }
    }

    #[test]
    fn partial_tables_keep_gesture_specific_defaults() {
        let config = Config::parse(
            "device_name = 'ASCP1201'\n[seek]\ninvert = true\n[volume]\nenabled = false",
        )
        .unwrap();
        assert_eq!(config.device_name.as_deref(), Some("ASCP1201"));
        assert_eq!(config.seek.step_mm, 12.0);
        assert!(config.seek.enabled && config.seek.invert);
        assert!(!config.volume.enabled);
        assert_eq!(config.volume.step_mm, 5.0);
    }

    #[test]
    fn rejects_unknown_keys_invalid_values_and_types() {
        for (contents, field) in [
            ("unknown = true", "unknown"),
            ("[volume]\nunknown = true", "unknown"),
            ("[notifications]\ninvert = true", "invert"),
            ("[quick_settings]\nstep_mm = 2", "step_mm"),
            ("device_name = '  '", "device_name"),
            ("edge_mm = nan", "edge_mm"),
            ("top_mm = inf", "top_mm"),
            ("corner_mm = 8.1", "corner_mm"),
            ("activation_mm = 0", "activation_mm"),
            ("max_steps_per_frame = 11", "max_steps_per_frame"),
            ("[seek]\nstep_mm = -inf", "seek.step_mm"),
            ("[brightness]\nstep_mm = 'cinco'", "step_mm"),
            ("[notifications]\ntap_ms = 701", "notifications.tap_ms"),
        ] {
            let error = Config::parse(contents).unwrap_err().to_string();
            assert!(error.contains(field), "{contents}: {error}");
        }
    }

    #[test]
    fn missing_file_is_optional_only_for_implicit_path() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("packaging/absent.toml");
        assert_eq!(Config::load(&path, true).unwrap(), Config::default());
        assert!(
            Config::load(&path, false)
                .unwrap_err()
                .to_string()
                .contains("absent.toml")
        );
    }
}
