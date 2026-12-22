#![allow(dead_code)]
//! Pure-Rust DICOM medical imaging workbench core for QuickAgent (医学工作台).
//!
//! Provides:
//! - Standard DICOM Part 10 / directory / DICOMDIR / multi-frame decoding (`dicom_io`)
//! - 16-bit calibrated HU / modality pixel buffers & exact physical-mm measurements (`measure`)
//! - Real-time WL/WW, pseudo-color LUTs, transforms, vector annotations & contact-sheet montages (`render`)
//! - Synthetic dual-timepoint Chest CT DICOM phantom generator (`phantom`)
//! - Multi-viewport synchronized workspace with undo/redo & PHI anonymization (`workspace`)
//! - Loopback Axum HTTP routes shared live between `desktop-iced` UI and AI tools (`routes`)

pub mod dicom_io;
pub mod measure;
pub mod model;
pub mod phantom;
pub mod render;
pub mod routes;
pub mod volume3d;
pub mod workspace;

pub use model::*;
pub use workspace::{MedicalWorkspace, global_workspace};
