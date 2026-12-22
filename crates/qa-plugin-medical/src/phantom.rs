use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use dicom_core::{DataElement, PrimitiveValue, VR};
use dicom_dictionary_std::{tags, uids};
use dicom_object::{FileMetaTableBuilder, InMemDicomObject};

/// Generate a realistic, standard-compliant dual-series Chest CT phantom in DICOM Part 10 format.
///
/// Series 1 (`current`): 24 axial slices, 256x256, 1.25mm slice thickness, 1.35mm pixel spacing.
///   Contains thorax soft tissue, bilateral lung fields (-820 HU), mediastinum (+45 HU),
///   aorta (+180 HU), spine/ribs/sternum (+750..+920 HU), trachea (-990 HU),
///   a right upper-lobe pulmonary nodule (~12mm, +35 HU) around slices 10..15,
///   and a small calcified granuloma (+420 HU) in the left lung.
/// Series 2 (`prior`): 24 axial slices matching Z coordinates from 6 months prior,
///   where the right upper-lobe nodule is smaller (~8.5mm), ideal for synchronized comparison.
pub fn generate_demo_chest_ct(dir: &Path) -> Result<PathBuf> {
    let s1_dir = dir.join("series_01_chest_ct_current");
    let s2_dir = dir.join("series_02_chest_ct_prior");
    fs::create_dir_all(&s1_dir)?;
    fs::create_dir_all(&s2_dir)?;

    let study_uid = "1.2.826.0.1.3680043.8.498.20260401.1001";
    let s1_uid = "1.2.826.0.1.3680043.8.498.20260401.1001.1";
    let s2_uid = "1.2.826.0.1.3680043.8.498.20260401.1001.2";

    write_series(
        &s1_dir,
        study_uid,
        s1_uid,
        1,
        "Chest CT Thin 1.25mm (Current)",
        "20260410",
        12.0, // current nodule diameter in mm
    )?;
    write_series(
        &s2_dir,
        study_uid,
        s2_uid,
        2,
        "Chest CT Thin 1.25mm (Prior -6m)",
        "20251010",
        8.5, // prior nodule diameter in mm
    )?;

    Ok(dir.to_path_buf())
}

fn write_series(
    out_dir: &Path,
    study_uid: &str,
    series_uid: &str,
    series_number: i32,
    series_desc: &str,
    study_date: &str,
    nodule_diameter_mm: f64,
) -> Result<()> {
    const ROWS: u16 = 256;
    const COLS: u16 = 256;
    const SLICES: usize = 24;
    const SPACING_MM: f64 = 1.35;
    const THICKNESS_MM: f64 = 1.25;
    const INTERCEPT: f64 = -1024.0;

    let nodule_radius_px = (nodule_diameter_mm * 0.5) / SPACING_MM;

    for slice_idx in 0..SLICES {
        let z_mm = -120.0 + (slice_idx as f64) * THICKNESS_MM * 2.0;
        let z_norm = (slice_idx as f64) / ((SLICES - 1) as f64); // 0..1

        let mut pixel_bytes = Vec::with_capacity((ROWS as usize) * (COLS as usize) * 2);
        for y in 0..ROWS {
            let ny = (y as f64 - 128.0) / 100.0;
            for x in 0..COLS {
                let nx = (x as f64 - 128.0) / 100.0;
                let hu = sample_chest_hu(
                    x as f64,
                    y as f64,
                    nx,
                    ny,
                    z_norm,
                    slice_idx,
                    nodule_radius_px,
                );
                let stored = (hu - INTERCEPT).round().clamp(0.0, 4095.0) as u16;
                pixel_bytes.extend_from_slice(&stored.to_le_bytes());
            }
        }

        let sop_uid = format!("{series_uid}.{}", slice_idx + 1);
        let mut obj = InMemDicomObject::new_empty();

        // Patient / Study / Series metadata
        obj.put(DataElement::new(
            tags::PATIENT_NAME,
            VR::PN,
            PrimitiveValue::from("DEMO^CHEST_PHANTOM"),
        ));
        obj.put(DataElement::new(
            tags::PATIENT_ID,
            VR::LO,
            PrimitiveValue::from("QA-PHANTOM-001"),
        ));
        obj.put(DataElement::new(
            tags::PATIENT_SEX,
            VR::CS,
            PrimitiveValue::from("M"),
        ));
        obj.put(DataElement::new(
            tags::PATIENT_BIRTH_DATE,
            VR::DA,
            PrimitiveValue::from("19780514"),
        ));
        obj.put(DataElement::new(
            tags::INSTITUTION_NAME,
            VR::LO,
            PrimitiveValue::from("QuickAgent Medical Workbench Demo"),
        ));
        obj.put(DataElement::new(
            tags::MODALITY,
            VR::CS,
            PrimitiveValue::from("CT"),
        ));
        obj.put(DataElement::new(
            tags::STUDY_INSTANCE_UID,
            VR::UI,
            PrimitiveValue::from(study_uid),
        ));
        obj.put(DataElement::new(
            tags::SERIES_INSTANCE_UID,
            VR::UI,
            PrimitiveValue::from(series_uid),
        ));
        obj.put(DataElement::new(
            tags::SOP_CLASS_UID,
            VR::UI,
            PrimitiveValue::from(uids::CT_IMAGE_STORAGE),
        ));
        obj.put(DataElement::new(
            tags::SOP_INSTANCE_UID,
            VR::UI,
            PrimitiveValue::from(sop_uid.as_str()),
        ));
        obj.put(DataElement::new(
            tags::STUDY_DATE,
            VR::DA,
            PrimitiveValue::from(study_date),
        ));
        obj.put(DataElement::new(
            tags::STUDY_DESCRIPTION,
            VR::LO,
            PrimitiveValue::from("Thorax High-Resolution CT Phantom"),
        ));
        obj.put(DataElement::new(
            tags::SERIES_DESCRIPTION,
            VR::LO,
            PrimitiveValue::from(series_desc),
        ));
        obj.put(DataElement::new(
            tags::SERIES_NUMBER,
            VR::IS,
            PrimitiveValue::from(series_number.to_string()),
        ));
        obj.put(DataElement::new(
            tags::INSTANCE_NUMBER,
            VR::IS,
            PrimitiveValue::from((slice_idx + 1).to_string()),
        ));

        // Spatial calibration
        obj.put(DataElement::new(
            tags::PIXEL_SPACING,
            VR::DS,
            PrimitiveValue::from(format!("{SPACING_MM:.2}\\{SPACING_MM:.2}")),
        ));
        obj.put(DataElement::new(
            tags::SLICE_THICKNESS,
            VR::DS,
            PrimitiveValue::from(format!("{THICKNESS_MM:.2}")),
        ));
        obj.put(DataElement::new(
            tags::SLICE_LOCATION,
            VR::DS,
            PrimitiveValue::from(format!("{z_mm:.2}")),
        ));
        obj.put(DataElement::new(
            tags::IMAGE_POSITION_PATIENT,
            VR::DS,
            PrimitiveValue::from(format!("-172.8\\-172.8\\{z_mm:.2}")),
        ));
        obj.put(DataElement::new(
            tags::IMAGE_ORIENTATION_PATIENT,
            VR::DS,
            PrimitiveValue::from("1\\0\\0\\0\\1\\0"),
        ));

        // Image pixel module
        obj.put(DataElement::new(
            tags::SAMPLES_PER_PIXEL,
            VR::US,
            PrimitiveValue::from(1u16),
        ));
        obj.put(DataElement::new(
            tags::PHOTOMETRIC_INTERPRETATION,
            VR::CS,
            PrimitiveValue::from("MONOCHROME2"),
        ));
        obj.put(DataElement::new(
            tags::ROWS,
            VR::US,
            PrimitiveValue::from(ROWS),
        ));
        obj.put(DataElement::new(
            tags::COLUMNS,
            VR::US,
            PrimitiveValue::from(COLS),
        ));
        obj.put(DataElement::new(
            tags::BITS_ALLOCATED,
            VR::US,
            PrimitiveValue::from(16u16),
        ));
        obj.put(DataElement::new(
            tags::BITS_STORED,
            VR::US,
            PrimitiveValue::from(12u16),
        ));
        obj.put(DataElement::new(
            tags::HIGH_BIT,
            VR::US,
            PrimitiveValue::from(11u16),
        ));
        obj.put(DataElement::new(
            tags::PIXEL_REPRESENTATION,
            VR::US,
            PrimitiveValue::from(0u16),
        ));
        obj.put(DataElement::new(
            tags::RESCALE_INTERCEPT,
            VR::DS,
            PrimitiveValue::from("-1024"),
        ));
        obj.put(DataElement::new(
            tags::RESCALE_SLOPE,
            VR::DS,
            PrimitiveValue::from("1"),
        ));
        obj.put(DataElement::new(
            tags::WINDOW_CENTER,
            VR::DS,
            PrimitiveValue::from("-600"),
        ));
        obj.put(DataElement::new(
            tags::WINDOW_WIDTH,
            VR::DS,
            PrimitiveValue::from("1500"),
        ));
        obj.put(DataElement::new(
            tags::PIXEL_DATA,
            VR::OW,
            PrimitiveValue::U8(pixel_bytes.into()),
        ));

        let file_obj = obj
            .with_meta(
                FileMetaTableBuilder::new()
                    .transfer_syntax(uids::EXPLICIT_VR_LITTLE_ENDIAN)
                    .media_storage_sop_class_uid(uids::CT_IMAGE_STORAGE)
                    .media_storage_sop_instance_uid(sop_uid),
            )
            .context("failed to build DICOM file meta table")?;

        let file_path = out_dir.join(format!("slice_{:03}.dcm", slice_idx + 1));
        file_obj
            .write_to_file(&file_path)
            .with_context(|| format!("failed to write synthetic slice {}", file_path.display()))?;
    }

    Ok(())
}

fn sample_chest_hu(
    x: f64,
    y: f64,
    nx: f64,
    ny: f64,
    z_norm: f64,
    slice_idx: usize,
    nodule_radius_px: f64,
) -> f64 {
    // CT table below patient
    if y > 224.0 && y < 236.0 && (x - 128.0).abs() < 92.0 {
        return -150.0;
    }

    // Outer thorax contour (slightly narrower near apex)
    let scale_x = 0.88 + 0.10 * (z_norm * std::f64::consts::PI).sin();
    let scale_y = 0.68 + 0.08 * (z_norm * std::f64::consts::PI).sin();
    let body_r = (nx / scale_x).powi(2) + (ny / scale_y).powi(2);
    if body_r > 1.0 {
        return -1000.0; // outside air
    }

    // Subcutaneous fat ring vs chest wall muscle
    let mut hu = if body_r > 0.82 {
        -95.0 // fat
    } else {
        48.0 // chest wall soft tissue
    };

    // Bilateral lung fields (radiological view: patient's right is image left!)
    let lung_scale = 0.62 + 0.38 * (z_norm * std::f64::consts::PI).sin();
    let rx_r = 0.34 * lung_scale;
    let ry_r = 0.44 * lung_scale;
    let right_lung = ((nx + 0.36) / rx_r).powi(2) + ((ny + 0.03) / ry_r).powi(2);
    let left_lung = ((nx - 0.36) / rx_r).powi(2) + ((ny + 0.03) / ry_r).powi(2);

    let in_lung = right_lung < 1.0 || left_lung < 1.0;
    if in_lung {
        // Subtle bronchovascular markings inside lung parenchyma
        let vessels = ((x * 0.19 + z_norm * 4.0).sin() * (y * 0.21 - z_norm * 3.0).cos()).abs();
        hu = -830.0 + vessels * 75.0;
    }

    // Central mediastinum & heart (larger in lower slices)
    let heart_r = ((nx - 0.08 * z_norm) / (0.24 + 0.10 * z_norm)).powi(2)
        + ((ny + 0.10) / (0.25 + 0.08 * z_norm)).powi(2);
    if heart_r < 1.0 {
        hu = 48.0;
    }

    // Ascending & descending aorta (contrast-enhanced +185 HU)
    let desc_aorta = (x - 139.0).powi(2) + (y - 154.0).powi(2);
    if desc_aorta < 8.5 * 8.5 {
        hu = 185.0;
    }
    let asc_aorta = (x - 120.0).powi(2) + (y - 108.0).powi(2);
    if asc_aorta < 9.5 * 9.5 && z_norm < 0.65 {
        hu = 190.0;
    }

    // Trachea / main carina (airway -990 HU)
    if z_norm < 0.55 {
        let trachea = (x - 128.0).powi(2) + (y - 122.0).powi(2);
        if trachea < 7.0 * 7.0 {
            hu = -990.0;
        }
    }

    // Spine vertebral body (+720 HU cortex, +310 HU trabecular)
    let spine = ((x - 128.0) / 15.0).powi(2) + ((y - 176.0) / 13.0).powi(2);
    if spine < 1.0 {
        hu = if spine > 0.62 { 760.0 } else { 320.0 };
    }
    // Spinal canal
    let canal = (x - 128.0).powi(2) + (y - 190.0).powi(2);
    if canal < 5.5 * 5.5 {
        hu = 15.0;
    }

    // Sternum (+680 HU)
    let sternum = ((x - 128.0) / 11.0).powi(2) + ((y - 68.0) / 4.5).powi(2);
    if sternum < 1.0 {
        hu = 680.0;
    }

    // Bilateral ribs along chest wall (periodic in Z)
    let rib_phase = ((slice_idx as f64 * 0.9).sin()).abs();
    if rib_phase > 0.45 && body_r > 0.62 && body_r < 0.78 {
        let angle = ny.atan2(nx).abs();
        if angle > 0.35 && angle < 2.75 {
            hu = 840.0;
        }
    }

    // Right upper-lobe pulmonary nodule (image left, x=88, y=112, centered on slice 12)
    let dz = (slice_idx as f64 - 12.0) * 1.85;
    let dx = x - 88.0;
    let dy = y - 112.0;
    let dist_3d = (dx * dx + dy * dy + dz * dz).sqrt();
    if dist_3d <= nodule_radius_px {
        // Soft tissue nodule with slight core density gradient (+20..+55 HU)
        let frac = 1.0 - (dist_3d / nodule_radius_px).clamp(0.0, 1.0);
        hu = -120.0 + frac * 175.0;
    }

    // Small calcified granuloma in left lung (x=172, y=132, slices 14..16, +420 HU)
    let gdz = (slice_idx as f64 - 15.0) * 2.0;
    let gd = ((x - 172.0).powi(2) + (y - 132.0).powi(2) + gdz * gdz).sqrt();
    if gd <= 3.2 {
        hu = 420.0;
    }

    // Deterministic gentle quantum mottle noise (+/- 10 HU)
    let hash = ((x as u32).wrapping_mul(374761393)
        ^ (y as u32).wrapping_mul(668265263)
        ^ (slice_idx as u32).wrapping_mul(2147483647))
        .wrapping_mul(1274126177);
    let noise = ((hash >> 24) as f64 / 255.0 - 0.5) * 18.0;
    hu + noise
}
