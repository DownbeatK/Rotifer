// SPDX-License-Identifier: GPL-3.0-or-later
//! Objectives and calibrations, kept in a small JSON file.

use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::measure::Setup;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Calibration {
    pub setup: Setup,
    pub um_per_px: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    pub objectives: Vec<String>,
    #[serde(default)]
    pub calibrations: Vec<Calibration>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            objectives: ["4×", "10×", "40×", "100×"].map(String::from).to_vec(),
            calibrations: Vec::new(),
        }
    }
}

pub fn default_path() -> PathBuf {
    gtk::glib::user_config_dir().join("rotifer/settings.json")
}

impl Settings {
    /// A missing file gives the defaults. A damaged file is an error, so that
    /// the caller can keep it instead of silently losing calibrations.
    pub fn load(path: &Path) -> Result<Self> {
        let text = match fs::read_to_string(path) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            other => other.with_context(|| format!("Could not read {}", path.display()))?,
        };
        let mut settings: Self = serde_json::from_str(&text)
            .with_context(|| format!("{} is damaged", path.display()))?;
        settings
            .calibrations
            .retain(|c| c.um_per_px.is_finite() && c.um_per_px > 0.0);
        if settings.objectives.is_empty() {
            settings.objectives = Self::default().objectives;
        }
        Ok(settings)
    }

    /// Write to a temporary file first so a crash cannot truncate the old one.
    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let temp = path.with_extension("json.new");
        let mut file = fs::File::create(&temp)?;
        file.write_all(&serde_json::to_vec_pretty(self)?)?;
        file.sync_all()?;
        fs::rename(&temp, path).with_context(|| format!("Could not save {}", path.display()))
    }

    pub fn scale_for(&self, setup: &Setup) -> Option<f64> {
        self.calibrations
            .iter()
            .find(|c| &c.setup == setup)
            .map(|c| c.um_per_px)
    }

    pub fn calibrate(&mut self, setup: Setup, um_per_px: f64) {
        self.calibrations.retain(|c| c.setup != setup);
        self.calibrations.push(Calibration { setup, um_per_px });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calibration_is_saved_per_setup() {
        let dir = std::env::temp_dir().join(format!("rotifer-settings-{}", std::process::id()));
        let path = dir.join("settings.json");
        let setup = Setup {
            camera: "Cam".into(),
            objective: "10×".into(),
            width: 2592,
            height: 1944,
        };
        let mut settings = Settings::load(&path).unwrap();
        settings.calibrate(setup.clone(), 1.0);
        settings.calibrate(setup.clone(), 0.5);
        settings.save(&path).unwrap();

        let loaded = Settings::load(&path).unwrap();
        assert_eq!(loaded, settings);
        assert_eq!(loaded.calibrations.len(), 1);
        assert_eq!(loaded.scale_for(&setup), Some(0.5));
        let other = Setup {
            width: 1280,
            height: 960,
            ..setup
        };
        assert_eq!(loaded.scale_for(&other), None);

        fs::write(&path, "{ broken").unwrap();
        assert!(Settings::load(&path).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
