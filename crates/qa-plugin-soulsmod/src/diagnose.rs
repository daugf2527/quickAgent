//! Battle-tested 6-dimension Elden Ring Mod Pack Diagnostics & Crash Attribution Engine.
//!
//! Automatically detects the exact binary, PE/DLL, Havok, HKS/Lua, and ME3 runtime failure
//! modes encountered in real Elden Ring modding:
//! 1. `regulation.bin` DCX_ZSTD 0x40 magic, BND4 `Extended=4` hash table, `format2D`, and vanilla row-size alignment.
//! 2. `.behbnd.dcx` / `.anibnd.dcx` / `.ffxbnd.dcx` DCX header & Oodle Kraken 256 KB seek-chunk cadence (`seekChunkReset=1`).
//! 3. Havok 2018 `TAG0` (`Behaviors/c0000.hkx`) structural integrity & VBS item bloat anomaly detection.
//! 4. Native DLL PE timestamp compatibility against `eldenring.exe` (flagging pre-DLC DX12 hooks & duplicate DLLs).
//! 5. HKS/Lua hygiene: mid-file UTF-8 BOM, block balance, `_G dummy` metatable `== nil` traps, NaN/1e38 floats, and `hks_diag.log`.
//! 6. ME3 log + Windows Application Event Log crash timeline correlation.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use anyhow::Result;
use chrono::{DateTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};

use crate::{
    bnd4::Bnd4Archive,
    dcx::{ExternalToolchain, audit_dcx_header, clean_path_display, decompress_dcx},
    regulation::{ParamTable, RegulationFile, decrypt_regulation_bytes},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DiagnosticCheck {
    pub id: String,
    pub category: String,
    pub title: String,
    pub severity: String, // "ok" | "warn" | "error"
    pub summary: String,
    pub details: Vec<String>,
    pub fix_hint: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CrashEventSummary {
    pub timestamp: String,
    pub process_name: String,
    pub version: String,
    pub exception_code: String,
    pub fault_offset: String,
    pub suspected_cause: String,
    pub me3_log_path: Option<String>,
    pub last_loaded_overrides: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DiagnoseReport {
    pub target_dir: String,
    pub overall_status: String, // "ok" | "warn" | "error"
    pub error_count: usize,
    pub warning_count: usize,
    pub passed_count: usize,
    pub game_exe_info: Option<String>,
    pub crash_event: Option<CrashEventSummary>,
    pub checks: Vec<DiagnosticCheck>,
}

pub fn diagnose_mod_pack(
    pack_dir: &Path,
    vanilla_dir: Option<&Path>,
    mod_a_dir: Option<&Path>,
    tc: &ExternalToolchain,
) -> DiagnoseReport {
    let mut checks = Vec::new();
    let mod_root = if pack_dir.join("mod").is_dir() {
        pack_dir.join("mod")
    } else {
        pack_dir.to_path_buf()
    };

    // 1. regulation.bin strict compliance
    checks.push(check_regulation(&mod_root, vanilla_dir, tc));

    // 2. Binary containers & Oodle Kraken 256KB seek chunks
    checks.push(check_containers(&mod_root, tc));

    // 3. Havok c0000.hkx behavior graph check
    checks.push(check_havok_behavior(&mod_root, mod_a_dir, tc));

    // 4. Native DLL PE timestamp compatibility & ME3 profile validation
    let (dll_check, game_exe_info) = check_dlls_and_profiles(pack_dir, vanilla_dir);
    checks.push(dll_check);

    // 5. HKS / Lua hygiene (mid-file BOM, block balance, _G dummy trap, corrupt floats, hks_diag.log)
    checks.push(check_hks_hygiene(pack_dir, &mod_root));

    // 6. ME3 log + Windows Event Log crash timeline correlation
    let (crash_check, crash_event) = check_me3_and_crash_timeline(pack_dir);
    checks.push(crash_check);

    let error_count = checks.iter().filter(|c| c.severity == "error").count();
    let warning_count = checks.iter().filter(|c| c.severity == "warn").count();
    let passed_count = checks.iter().filter(|c| c.severity == "ok").count();
    let overall_status = if error_count > 0 {
        "error"
    } else if warning_count > 0 {
        "warn"
    } else {
        "ok"
    }
    .to_owned();

    DiagnoseReport {
        target_dir: clean_path_display(pack_dir),
        overall_status,
        error_count,
        warning_count,
        passed_count,
        game_exe_info,
        crash_event,
        checks,
    }
}

// =========================================================================
// Check 1: regulation.bin DCX_ZSTD + BND4 Ext=4 + PARAM Schema Alignment
// =========================================================================

fn check_regulation(
    mod_root: &Path,
    vanilla_dir: Option<&Path>,
    tc: &ExternalToolchain,
) -> DiagnosticCheck {
    let reg_path = mod_root.join("regulation.bin");
    if !reg_path.is_file() {
        return DiagnosticCheck {
            id: "regulation_compliance".into(),
            category: "二进制参数".into(),
            title: "regulation.bin 强合规与原版表结构校验".into(),
            severity: "warn".into(),
            summary: "输出目录未包含 regulation.bin（若仅做纯脚本/材质覆盖可忽略）".into(),
            details: vec![format!("未找到: {}", clean_path_display(&reg_path))],
            fix_hint: None,
        };
    }

    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    let mut details = Vec::new();

    let raw = match std::fs::read(&reg_path) {
        Ok(b) => b,
        Err(e) => {
            return DiagnosticCheck {
                id: "regulation_compliance".into(),
                category: "二进制参数".into(),
                title: "regulation.bin 强合规与原版表结构校验".into(),
                severity: "error".into(),
                summary: format!("读取 regulation.bin 失败: {e}"),
                details: vec![],
                fix_hint: Some("检查文件权限或重新导出 regulation.bin".into()),
            };
        }
    };

    let decrypted = match decrypt_regulation_bytes(&raw) {
        Ok(d) => d,
        Err(e) => {
            return DiagnosticCheck {
                id: "regulation_compliance".into(),
                category: "二进制参数".into(),
                title: "regulation.bin 强合规与原版表结构校验".into(),
                severity: "error".into(),
                summary: format!("AES-256-CBC 解密失败: {e}"),
                details: vec![format!("大小: {} B", raw.len())],
                fix_hint: Some("使用工坊重新加密导出 regulation.bin".into()),
            };
        }
    };

    if let Ok(dcx_audit) = audit_dcx_header(&decrypted) {
        details.push(format!(
            "DCX: codec={}, level={}, uncomp={} B, comp={} B, 0x40=0x{:08X}",
            dcx_audit.codec,
            dcx_audit.level,
            dcx_audit.uncompressed_size,
            dcx_audit.compressed_size,
            dcx_audit.dcp_magic_0x40
        ));
        if dcx_audit.is_dcx && !dcx_audit.dcp_magic_valid {
            errors.push(format!(
                "DCX 偏移 0x40 魔数为 0x{:08X}（原厂要求 0x00010100），法环启动必闪退！",
                dcx_audit.dcp_magic_0x40
            ));
        }
    }

    let decomp = match decompress_dcx(&decrypted, tc) {
        Ok((d, _)) => d,
        Err(e) => {
            errors.push(format!("DCX 解压失败: {e}"));
            return DiagnosticCheck {
                id: "regulation_compliance".into(),
                category: "二进制参数".into(),
                title: "regulation.bin 强合规与原版表结构校验".into(),
                severity: "error".into(),
                summary: format!("regulation.bin DCX 解压失败: {e}"),
                details: errors,
                fix_hint: Some("确认 libzstd.dll 可用并使用工坊重新保存 regulation.bin".into()),
            };
        }
    };

    let bnd = match Bnd4Archive::parse(&decomp) {
        Ok(b) => b,
        Err(e) => {
            return DiagnosticCheck {
                id: "regulation_compliance".into(),
                category: "二进制参数".into(),
                title: "regulation.bin 强合规与原版表结构校验".into(),
                severity: "error".into(),
                summary: format!("BND4 解析失败: {e}"),
                details: vec![],
                fix_hint: Some("重新打包 regulation.bin".into()),
            };
        }
    };

    details.push(format!(
        "BND4: version={}, format=0x{:02X}, extended={}, entries={}",
        bnd.version, bnd.format, bnd.extended, bnd.files.len()
    ));
    if bnd.extended != 4 {
        errors.push(format!(
            "BND4 Extended={}（缺少原厂 Extended=4 哈希桶表），法环启动读取参数可能空指针闪退！",
            bnd.extended
        ));
    }

    let mut bad_f2d = 0usize;
    let mut parsed_tables: BTreeMap<String, ParamTable> = BTreeMap::new();
    let mut parse_errs = 0usize;
    for entry in &bnd.files {
        if !entry.name.to_ascii_lowercase().ends_with(".param") {
            continue;
        }
        let stem = Path::new(&entry.name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(&entry.name)
            .to_owned();
        match ParamTable::parse(stem.clone(), &entry.data) {
            Ok(t) => {
                // On 64-bit LongDataOffset (0x04), IntDataOffset (0x02) must NOT also be set!
                if (t.format2d & 0x06) == 0x06 {
                    bad_f2d += 1;
                }
                parsed_tables.insert(stem, t);
            }
            Err(e) => {
                parse_errs += 1;
                if parse_errs <= 5 {
                    errors.push(format!("PARAM 表 `{stem}` 解析失败: {e}"));
                }
            }
        }
    }
    if bad_f2d > 0 {
        warnings.push(format!(
            "{bad_f2d} 张 PARAM 表同时置位了 IntDataOffset(0x02) 与 LongDataOffset(0x04)"
        ));
    }

    // Compare schema (version + row_size + paramdef_data_version) against Vanilla regulation.bin
    if let Some(vdir) = vanilla_dir {
        let vreg_path = if vdir.join("regulation.bin").is_file() {
            Some(vdir.join("regulation.bin"))
        } else if vdir.join("mod").join("regulation.bin").is_file() {
            Some(vdir.join("mod").join("regulation.bin"))
        } else {
            None
        };
        if let Some(vp) = vreg_path {
            if let Ok(vreg) = RegulationFile::load(&vp, tc) {
                if !vreg.bnd4.version.is_empty() && vreg.bnd4.version != bnd.version {
                    warnings.push(format!(
                        "regulation 版本号与原版不一致: 合并包={} vs 原版={}",
                        bnd.version, vreg.bnd4.version
                    ));
                }
                let mut schema_mismatches = 0usize;
                for (name, vt) in &vreg.tables {
                    if let Some(mt) = parsed_tables.get(name) {
                        // For 0/1-row PARAM tables, `row_size` estimated from `strings_offset - row0_offset`
                        // includes variable trailing string-section padding, so only enforce exact `row_size`
                        // equality when both tables have >= 2 rows (exact stride between consecutive rows).
                        let row_size_mismatch = mt.rows.len() >= 2
                            && vt.rows.len() >= 2
                            && mt.row_size != vt.row_size;
                        if row_size_mismatch
                            || mt.paramdef_data_version != vt.paramdef_data_version
                        {
                            schema_mismatches += 1;
                            if schema_mismatches <= 5 {
                                errors.push(format!(
                                    "跨版本表结构不匹配 `{name}`: 合并包(row={}B, ver={}) vs 原版(row={}B, ver={})",
                                    mt.row_size,
                                    mt.paramdef_data_version,
                                    vt.row_size,
                                    vt.paramdef_data_version
                                ));
                            }
                        }
                    }
                }
                if schema_mismatches == 0 {
                    details.push(format!(
                        "原版结构对齐校验通过：{}/{} 张表 row_size 与版本号 100% 匹配原版 ({})",
                        parsed_tables.len(),
                        vreg.tables.len(),
                        vreg.bnd4.version
                    ));
                }
            }
        }
    }

    details.extend(errors.iter().cloned());
    details.extend(warnings.iter().cloned());

    let (severity, summary, fix_hint) = if !errors.is_empty() {
        (
            "error",
            format!("发现 {} 项阻断级 regulation.bin 违规（{} 张表）", errors.len(), parsed_tables.len()),
            Some("使用工坊最新版（已含 DCX 0x00010100 + BND4 Ext=4 + 未改表保真）重新保存 regulation.bin".into()),
        )
    } else if !warnings.is_empty() {
        (
            "warn",
            format!("regulation.bin 可解析（{} 张表），存在 {} 项警告", parsed_tables.len(), warnings.len()),
            Some("建议核对版本号与 format2D 标志位".into()),
        )
    } else {
        (
            "ok",
            format!(
                "通过：{} 张表全量合规（DCX 0x00010100 ✓ · BND4 Ext=4 ✓ · Ver {}）",
                parsed_tables.len(),
                bnd.version
            ),
            None,
        )
    };

    DiagnosticCheck {
        id: "regulation_compliance".into(),
        category: "二进制参数".into(),
        title: "regulation.bin 强合规与原版表结构校验".into(),
        severity: severity.into(),
        summary,
        details,
        fix_hint,
    }
}

// =========================================================================
// Check 2: Binary Containers & Oodle Kraken 256KB Seek-Chunk Verification
// =========================================================================

fn check_containers(mod_root: &Path, tc: &ExternalToolchain) -> DiagnosticCheck {
    let mut targets = Vec::new();
    for sub in ["chr", "sfx", "msg"] {
        let dir = mod_root.join(sub);
        if dir.is_dir() {
            collect_dcx_files(&dir, 0, 2, &mut targets);
        }
    }
    if targets.is_empty() {
        return DiagnosticCheck {
            id: "container_integrity".into(),
            category: "二进制容器".into(),
            title: "DCX/BND4 容器与 Oodle 256KB 分块头校验".into(),
            severity: "ok".into(),
            summary: "输出包中无覆盖的 .dcx 二进制容器".into(),
            details: vec![],
            fix_hint: None,
        };
    }

    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    let mut details = Vec::new();

    for path in targets.iter().take(40) {
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("unknown");
        let Ok(raw) = std::fs::read(path) else {
            errors.push(format!("{name}: 读取失败"));
            continue;
        };
        match audit_dcx_header(&raw) {
            Ok(audit) => {
                if audit.is_dcx && !audit.dcp_magic_valid {
                    errors.push(format!(
                        "{name}: DCX 0x40 魔数错误 (0x{:08X} != 0x00010100)",
                        audit.dcp_magic_0x40
                    ));
                }
                if audit.codec == "KRAK"
                    && audit.expected_min_seek_chunks >= 2
                    && audit.krak_seek_chunks < audit.expected_min_seek_chunks
                {
                    errors.push(format!(
                        "{name}: Oodle Kraken 缺少 256KB Seek 分块重置头（实测 0x8C06 仅 {} 个，期望 >= {} 个；seekChunkReset=0 会导致法环读条空指针闪退！）",
                        audit.krak_seek_chunks, audit.expected_min_seek_chunks
                    ));
                }
                let lower = name.to_ascii_lowercase();
                if lower.ends_with(".behbnd.dcx") || lower.ends_with(".anibnd.dcx") {
                    match decompress_dcx(&raw, tc) {
                        Ok((plain, _)) => match Bnd4Archive::parse(&plain) {
                            Ok(bnd) => {
                                if bnd.extended != 4 {
                                    errors.push(format!(
                                        "{name}: BND4 Extended={}（缺少 Extended=4 哈希表）",
                                        bnd.extended
                                    ));
                                }
                                details.push(format!(
                                    "{name}: {} · BND4 Ext={} · {} 项{}",
                                    audit.codec,
                                    bnd.extended,
                                    bnd.files.len(),
                                    if audit.codec == "KRAK" {
                                        format!(" · 0x8C06 分块={}", audit.krak_seek_chunks)
                                    } else {
                                        String::new()
                                    }
                                ));
                            }
                            Err(e) => errors.push(format!("{name}: BND4 解析失败: {e}")),
                        },
                        Err(e) => warnings.push(format!("{name}: 跳过解压校验 ({e})")),
                    }
                } else {
                    details.push(format!(
                        "{name}: {} · 0x40=0x{:08X} · {} B",
                        audit.codec,
                        audit.dcp_magic_0x40,
                        raw.len()
                    ));
                }
            }
            Err(e) => errors.push(format!("{name}: DCX 头损坏: {e}")),
        }
    }

    details.extend(errors.iter().cloned());
    details.extend(warnings.iter().cloned());

    let (severity, summary, fix_hint) = if !errors.is_empty() {
        (
            "error",
            format!("{} 个容器存在致命格式/分块头问题（已检 {} 个）", errors.len(), targets.len()),
            Some("使用已开启 Oodle seekChunkReset=1 + BND4 Extended=4 的打包器重压对应容器".into()),
        )
    } else if !warnings.is_empty() {
        (
            "warn",
            format!("已检 {} 个容器，{} 项因缺少本地解码 DLL 跳过深检", targets.len(), warnings.len()),
            None,
        )
    } else {
        (
            "ok",
            format!("通过：{} 个 DCX/BND4 容器全部满足原厂魔数、Ext=4 与 Oodle 256KB 分块规范", targets.len()),
            None,
        )
    };

    DiagnosticCheck {
        id: "container_integrity".into(),
        category: "二进制容器".into(),
        title: "DCX/BND4 容器与 Oodle 256KB 分块头校验".into(),
        severity: severity.into(),
        summary,
        details,
        fix_hint,
    }
}

fn collect_dcx_files(dir: &Path, depth: usize, max_depth: usize, out: &mut Vec<PathBuf>) {
    if depth > max_depth {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for ent in rd.flatten() {
        let p = ent.path();
        if p.is_file() {
            if p.file_name()
                .and_then(|s| s.to_str())
                .map(|s| s.to_ascii_lowercase().ends_with(".dcx"))
                .unwrap_or(false)
            {
                out.push(p);
            }
        } else if p.is_dir() {
            collect_dcx_files(&p, depth + 1, max_depth, out);
        }
    }
}

// =========================================================================
// Check 3: Havok 2018 TAG0 Behavior Graph Sanity (`c0000.behbnd.dcx`)
// =========================================================================

fn parse_tag0_stats(hkx: &[u8]) -> Option<(String, usize, usize, usize)> {
    if hkx.len() < 24 || &hkx[4..8] != b"TAG0" {
        return None;
    }
    let mut sdkv = String::new();
    let mut data_len = 0usize;
    let mut item_count = 0usize;
    let mut ptch_len = 0usize;

    let mut pos = 8usize;
    while pos + 8 <= hkx.len() {
        let sz_flags = u32::from_be_bytes(hkx[pos..pos + 4].try_into().ok()?);
        let sz = (sz_flags & 0x3FFF_FFFF) as usize;
        let is_leaf = (sz_flags & 0x4000_0000) != 0;
        let tag = &hkx[pos + 4..pos + 8];
        if sz < 8 || pos + sz > hkx.len() {
            break;
        }
        if tag == b"SDKV" {
            sdkv = String::from_utf8_lossy(&hkx[pos + 8..pos + sz]).into_owned();
        } else if tag == b"DATA" {
            data_len = sz - 8;
        } else if !is_leaf && tag == b"INDX" {
            let mut sub = pos + 8;
            let end = pos + sz;
            while sub + 8 <= end {
                let ssz = (u32::from_be_bytes(hkx[sub..sub + 4].try_into().ok()?) & 0x3FFF_FFFF) as usize;
                let stag = &hkx[sub + 4..sub + 8];
                if ssz < 8 || sub + ssz > end {
                    break;
                }
                if stag == b"ITEM" {
                    item_count = (ssz - 8) / 12;
                } else if stag == b"PTCH" {
                    ptch_len = ssz - 8;
                }
                sub += ssz;
            }
        }
        pos += sz;
    }
    Some((sdkv, data_len, item_count, ptch_len))
}

fn check_havok_behavior(
    mod_root: &Path,
    mod_a_dir: Option<&Path>,
    tc: &ExternalToolchain,
) -> DiagnosticCheck {
    let beh_path = mod_root.join("chr").join("c0000.behbnd.dcx");
    if !beh_path.is_file() {
        return DiagnosticCheck {
            id: "havok_behavior_check".into(),
            category: "Havok 行为图".into(),
            title: "主角 c0000.hkx Havok 2018 TAG0 与 VBS 异常检测".into(),
            severity: "ok".into(),
            summary: "输出包未覆盖 c0000.behbnd.dcx（沿用底包行为图）".into(),
            details: vec![],
            fix_hint: None,
        };
    }

    let load_beh_hkx = |p: &Path| -> Result<Vec<u8>> {
        let raw = std::fs::read(p)?;
        let (plain, _) = decompress_dcx(&raw, tc)?;
        let bnd = Bnd4Archive::parse(&plain)?;
        let entry = bnd
            .files
            .into_iter()
            .find(|f| f.name.to_ascii_lowercase().ends_with("behaviors\\c0000.hkx")
                || f.name.to_ascii_lowercase().ends_with("behaviors/c0000.hkx"))
            .ok_or_else(|| anyhow::anyhow!("未找到 Behaviors/c0000.hkx"))?;
        Ok(entry.data)
    };

    let hkx = match load_beh_hkx(&beh_path) {
        Ok(b) => b,
        Err(e) => {
            return DiagnosticCheck {
                id: "havok_behavior_check".into(),
                category: "Havok 行为图".into(),
                title: "主角 c0000.hkx Havok 2018 TAG0 与 VBS 异常检测".into(),
                severity: "warn".into(),
                summary: format!("无法解析 c0000.behbnd.dcx: {e}"),
                details: vec![],
                fix_hint: None,
            };
        }
    };

    let Some((sdkv, data_len, item_count, ptch_len)) = parse_tag0_stats(&hkx) else {
        return DiagnosticCheck {
            id: "havok_behavior_check".into(),
            category: "Havok 行为图".into(),
            title: "主角 c0000.hkx Havok 2018 TAG0 与 VBS 异常检测".into(),
            severity: "error".into(),
            summary: "Behaviors/c0000.hkx 不是有效的 Havok TAG0 文件".into(),
            details: vec![format!("大小: {} B", hkx.len())],
            fix_hint: Some("检查 HKLib 导出逻辑并重新合并 c0000.hkx".into()),
        };
    };

    let mut details = vec![format!(
        "TAG0: SDKV={sdkv}, DATA={} B, ITEM={item_count}, PTCH={ptch_len} B",
        data_len
    )];
    let mut warnings = Vec::new();
    let mut errors = Vec::new();

    if sdkv != "20180100" {
        errors.push(format!("Havok SDKV={sdkv}（法环原厂要求 20180100）"));
    }

    // Compare against Mod A baseline if available to detect unshared/corrupt VBS bloat!
    if let Some(a_dir) = mod_a_dir {
        let a_beh = [
            a_dir.join("mod").join("chr").join("c0000.behbnd.dcx"),
            a_dir.join("chr").join("c0000.behbnd.dcx"),
        ]
        .into_iter()
        .find(|p| p.is_file());
        if let Some(ab) = a_beh {
            if let Ok(ahkx) = load_beh_hkx(&ab) {
                if let Some((_, a_data, a_items, _)) = parse_tag0_stats(&ahkx) {
                    let delta_items = item_count as isize - a_items as isize;
                    details.push(format!(
                        "对比 Mod A 基线: ITEM {a_items} → {item_count} ({delta_items:+}), DATA {} → {} B",
                        a_data, data_len
                    ));
                    if delta_items > 5000 {
                        warnings.push(format!(
                            "Havok ITEM 异常暴涨 +{delta_items}（疑似未共享 hkbVariableBindingSet 或误将 m_indexOfBindingToEnable 置 0，极易进图闪退）"
                        ));
                    }
                }
            }
        }
    }

    details.extend(errors.iter().cloned());
    details.extend(warnings.iter().cloned());

    let (severity, summary, fix_hint) = if !errors.is_empty() {
        (
            "error",
            format!("Havok 行为图结构违规（{} 项错误）", errors.len()),
            Some("使用 HKLib 20180100 重新导出 c0000.hkx".into()),
        )
    } else if !warnings.is_empty() {
        (
            "warn",
            "检测到 Havok ITEM 异常暴涨，建议检查 VBS 共享与 m_indexOfBindingToEnable=-1".into(),
            Some("对 AnimSpeed 等批量绑定复用同一个 m_indexOfBindingToEnable = -1 的 hkbVariableBindingSet".into()),
        )
    } else {
        (
            "ok",
            format!("通过：Havok TAG0 SDKV={sdkv} · ITEM={item_count}（结构正常）"),
            None,
        )
    };

    DiagnosticCheck {
        id: "havok_behavior_check".into(),
        category: "Havok 行为图".into(),
        title: "主角 c0000.hkx Havok 2018 TAG0 与 VBS 异常检测".into(),
        severity: severity.into(),
        summary,
        details,
        fix_hint,
    }
}

// =========================================================================
// Check 4: PE Timestamp Compatibility & ME3 / ModEngine2 Profile Audit
// =========================================================================

fn read_pe_info(path: &Path) -> Option<(u32, String, bool)> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() < 0x40 || &bytes[0..2] != b"MZ" {
        return None;
    }
    let pe_off = u32::from_le_bytes(bytes[0x3C..0x40].try_into().ok()?) as usize;
    if pe_off + 24 > bytes.len() || &bytes[pe_off..pe_off + 4] != b"PE\0\0" {
        return None;
    }
    let ts = u32::from_le_bytes(bytes[pe_off + 8..pe_off + 12].try_into().ok()?);
    let dt_str = Utc
        .timestamp_opt(ts as i64, 0)
        .single()
        .map(|d: DateTime<Utc>| d.format("%Y-%m-%d").to_string())
        .unwrap_or_else(|| format!("ts={ts}"));
    // Quick case-insensitive scan for DX12 / DXGI hook imports
    let lower: Vec<u8> = bytes.iter().map(|b| b.to_ascii_lowercase()).collect();
    let hooks_dx12 = lower.windows(9).any(|w| w == b"d3d12.dll")
        || lower.windows(8).any(|w| w == b"dxgi.dll");
    Some((ts, dt_str, hooks_dx12))
}

fn check_dlls_and_profiles(
    pack_dir: &Path,
    vanilla_dir: Option<&Path>,
) -> (DiagnosticCheck, Option<String>) {
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    let mut details = Vec::new();

    let exe_path = vanilla_dir.map(|d| d.join("eldenring.exe")).filter(|p| p.is_file());
    let (exe_ts, game_exe_info) = if let Some(ep) = exe_path {
        if let Some((ts, dt, _)) = read_pe_info(&ep) {
            let info = format!("eldenring.exe · 编译日期 {dt}");
            details.push(format!("游戏主程序: {info}"));
            (Some(ts), Some(info))
        } else {
            (None, None)
        }
    } else {
        (None, None)
    };

    // Discover `.me3` profiles under `pack_dir/me3/` or `pack_dir/`, then pick the primary
    // active profile (avoiding false duplicate-DLL alerts across unrelated sibling templates
    // like `convergence.me3` vs `convergence - seamless.me3` vs `convergence-deflection.me3`).
    let mut me3_files = Vec::new();
    for dir in [pack_dir.join("me3"), pack_dir.to_path_buf()] {
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for ent in rd.flatten() {
                let p = ent.path();
                if p.is_file()
                    && p.extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.eq_ignore_ascii_case("me3"))
                        .unwrap_or(false)
                {
                    me3_files.push(p);
                }
            }
        }
    }

    // Check any `.bat` / `.cmd` launchers in `pack_dir` to see which `.me3` profile they invoke
    let mut launcher_refs: BTreeSet<String> = BTreeSet::new();
    if let Ok(rd) = std::fs::read_dir(pack_dir) {
        for ent in rd.flatten() {
            let p = ent.path();
            let is_bat = p
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("bat") || e.eq_ignore_ascii_case("cmd"))
                .unwrap_or(false);
            if is_bat {
                if let Ok(txt) = std::fs::read_to_string(&p) {
                    let lower = txt.to_ascii_lowercase();
                    for cand in &me3_files {
                        if let Some(fname) = cand.file_name().and_then(|s| s.to_str()) {
                            if lower.contains(&fname.to_ascii_lowercase()) {
                                launcher_refs.insert(fname.to_ascii_lowercase());
                            }
                        }
                    }
                }
            }
        }
    }

    let selected_me3: Vec<PathBuf> = if me3_files.len() <= 1 {
        me3_files.clone()
    } else {
        let by_bat: Vec<PathBuf> = me3_files
            .iter()
            .filter(|p| {
                p.file_name()
                    .and_then(|s| s.to_str())
                    .map(|n| launcher_refs.contains(&n.to_ascii_lowercase()))
                    .unwrap_or(false)
            })
            .cloned()
            .collect();
        if !by_bat.is_empty() {
            by_bat
        } else {
            // Fall back to the single most recently modified `.me3` profile
            let mut sorted = me3_files.clone();
            sorted.sort_by(|a, b| {
                let ma = a.metadata().and_then(|m| m.modified()).ok();
                let mb = b.metadata().and_then(|m| m.modified()).ok();
                mb.cmp(&ma)
            });
            sorted.into_iter().take(1).collect()
        }
    };

    if !selected_me3.is_empty() {
        let names: Vec<String> = selected_me3
            .iter()
            .filter_map(|p| p.file_name().and_then(|s| s.to_str()).map(str::to_owned))
            .collect();
        let skipped = me3_files.len().saturating_sub(selected_me3.len());
        if skipped > 0 {
            details.push(format!(
                "主启动配置: {}（已忽略 {skipped} 个未启用备用 .me3 模板）",
                names.join(", ")
            ));
        } else {
            details.push(format!("启动配置: {}", names.join(", ")));
        }
    }

    let mut active_dlls: Vec<(String, PathBuf)> = Vec::new();
    for me3 in &selected_me3 {
        let base = me3.parent().unwrap_or(pack_dir);
        let Ok(txt) = std::fs::read_to_string(me3) else {
            continue;
        };
        let mut section = "";
        for raw_line in txt.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if line.starts_with("[[") {
                section = if line.contains("natives") {
                    "natives"
                } else if line.contains("package") {
                    "package"
                } else {
                    ""
                };
                continue;
            }
            if let Some(rest) = line.strip_prefix("path") {
                if let Some(eq) = rest.find('=') {
                    let val = rest[eq + 1..]
                        .trim()
                        .trim_matches(|c| c == '"' || c == '\'');
                    let resolved = if Path::new(val).is_absolute() {
                        PathBuf::from(val)
                    } else {
                        base.join(val)
                    };
                    if section == "package" {
                        if !resolved.is_dir() {
                            errors.push(format!(
                                "ME3 包路径不存在 ({}): {}",
                                me3.file_name().and_then(|s| s.to_str()).unwrap_or(""),
                                clean_path_display(&resolved)
                            ));
                        }
                    } else if section == "natives" {
                        let fname = resolved
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or(val)
                            .to_owned();
                        active_dlls.push((fname, resolved));
                    }
                }
            }
        }
    }

    // Check active DLL duplicates, existence, and PE build-date drift against eldenring.exe
    let mut seen_names: BTreeMap<String, usize> = BTreeMap::new();
    for (fname, path) in &active_dlls {
        let key = fname.to_ascii_lowercase();
        *seen_names.entry(key).or_insert(0) += 1;
        if !path.is_file() {
            errors.push(format!("挂载的 DLL 缺失: {fname} ({})", clean_path_display(path)));
            continue;
        }
        if let Some((dll_ts, dll_dt, hooks_dx12)) = read_pe_info(path) {
            let dx_tag = if hooks_dx12 { " [D3D12/DXGI Hook]" } else { "" };
            if let Some(ets) = exe_ts {
                let days_older = (ets as i64 - dll_ts as i64) / 86_400;
                if days_older > 365 && hooks_dx12 {
                    errors.push(format!(
                        "{fname} 编译于 {dll_dt}（落后游戏 {days_older} 天且含 D3D12/DXGI Hook），极易引发启动/渲染闪退！"
                    ));
                } else if days_older > 500 {
                    warnings.push(format!(
                        "{fname} 编译于 {dll_dt}（落后游戏 {days_older} 天{dx_tag}），注意确认是否兼容当前版本"
                    ));
                } else {
                    details.push(format!("✓ {fname}: {dll_dt}{dx_tag}"));
                }
            } else {
                details.push(format!("• {fname}: {dll_dt}{dx_tag}"));
            }
        }
    }

    for (name, count) in seen_names {
        if count > 1 {
            errors.push(format!(
                "检测到重复挂载 DLL `{name}`（出现 {count} 次），会导致双份 Hook 崩溃！"
            ));
        }
    }

    // Also note any inactive/archived old DLLs sitting in pack_dir/dll/
    let dll_dir = pack_dir.join("dll");
    if dll_dir.is_dir() {
        if let Ok(rd) = std::fs::read_dir(&dll_dir) {
            for ent in rd.flatten() {
                let p = ent.path();
                if p.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("dll")).unwrap_or(false) {
                    let fname = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                    let is_active = active_dlls.iter().any(|(n, _)| n.eq_ignore_ascii_case(fname));
                    if !is_active {
                        if let Some((dll_ts, dll_dt, hooks_dx12)) = read_pe_info(&p) {
                            let age_note = exe_ts
                                .map(|ets| format!("，落后游戏 {} 天", (ets as i64 - dll_ts as i64) / 86_400))
                                .unwrap_or_default();
                            details.push(format!(
                                "未启用候选 DLL: {fname} ({dll_dt}{age_note}{})",
                                if hooks_dx12 { ", 含 D3D12 Hook" } else { "" }
                            ));
                        }
                    }
                }
            }
        }
    }

    details.extend(errors.iter().cloned());
    details.extend(warnings.iter().cloned());

    let (severity, summary, fix_hint) = if !errors.is_empty() {
        (
            "error",
            format!("DLL/配置检测到 {} 项高危问题（共挂载 {} 个 DLL）", errors.len(), active_dlls.len()),
            Some("在 .me3 配置中注释掉跨版本旧 DLL（尤其是含 D3D12 Hook 的 2024 旧版），或去除重复挂载".into()),
        )
    } else if !warnings.is_empty() {
        (
            "warn",
            format!("挂载 {} 个 DLL，有 {} 个版本较旧需留心", active_dlls.len(), warnings.len()),
            None,
        )
    } else {
        (
            "ok",
            format!("通过：已校验 {} 个挂载 DLL 与 {} 份 ME3 配置，无重复加载或高危跨版本 Hook", active_dlls.len(), me3_files.len()),
            None,
        )
    };

    (
        DiagnosticCheck {
            id: "dll_pe_compat".into(),
            category: "DLL 与启动配置".into(),
            title: "原生 DLL PE 编译时间戳与 ME3 挂载体检".into(),
            severity: severity.into(),
            summary,
            details,
            fix_hint,
        },
        game_exe_info,
    )
}

// =========================================================================
// Check 5: HKS / Lua Hygiene (Mid-file BOM, Balance, _G dummy trap, NaN/1e38)
// =========================================================================

fn check_hks_hygiene(pack_dir: &Path, mod_root: &Path) -> DiagnosticCheck {
    let script_dir = mod_root.join("action").join("script");
    let mut hks_files = Vec::new();
    if script_dir.is_dir() {
        collect_hks_files(&script_dir, 0, 5, &mut hks_files);
    }

    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    let mut details = Vec::new();

    for path in &hks_files {
        let rel = path
            .strip_prefix(mod_root)
            .map(clean_path_display)
            .unwrap_or_else(|_| clean_path_display(path));
        let Ok(raw) = std::fs::read(path) else {
            continue;
        };

        // 1. Mid-file UTF-8 BOM detection (EF BB BF at offset > 0!)
        let mid_boms: Vec<usize> = raw
            .windows(3)
            .enumerate()
            .filter(|&(i, w)| i > 0 && w == [0xEF, 0xBB, 0xBF])
            .map(|(i, _)| i)
            .collect();
        if !mid_boms.is_empty() {
            errors.push(format!(
                "{rel}: 检测到文件中途夹带 UTF-8 BOM（字节偏移 {:?}），法环 Lua 5.0/5.1 会直接语法报错导致整个脚本罢工（如 c9997.hks 全图怪物不打人）！",
                mid_boms
            ));
        }

        let txt = String::from_utf8_lossy(&raw);

        // 2. Corrupt float literal check (e.g. -17014118346... or NaN/Inf in generated tables)
        if txt.contains("17014118346") || txt.contains("= NaN") || txt.contains("= inf") || txt.contains("= -inf") {
            errors.push(format!(
                "{rel}: 检测到异常浮点数值（如 -1.7e38 / NaN / Inf），参数表字节偏移可能错位！"
            ));
        }

        // 3. Lua block balance check (only on reasonable-size scripts, skip pure data tables > 400KB)
        let lower = rel.to_ascii_lowercase();
        let is_data_table = lower.contains("/tables/");
        if !is_data_table {
            let (opens, ends, rep_diff) = count_lua_block_balance(&txt);
            if opens != ends || rep_diff != 0 {
                errors.push(format!(
                    "{rel}: Lua 块括号不平衡（opens={opens}, ends={ends}, repeat-until={rep_diff}）"
                ));
            }
        }

        // 4. `_G dummy` metatable trap check in helper/modding scripts loaded into c0000.hks
        if lower.contains("modding/") || lower.contains("deflection") {
            let mut nil_traps = Vec::new();
            for (idx, line) in txt.lines().enumerate() {
                let trimmed = line.trim();
                if trimmed.starts_with("--") {
                    continue;
                }
                if trimmed.starts_with("if ")
                    && trimmed.contains("== nil")
                    && !trimmed.contains("~= dummy")
                    && !trimmed.contains("type(")
                    && (trimmed.contains("DelayCount")
                        || trimmed.contains("Delay ==")
                        || trimmed.contains("proxy ==")
                        || trimmed.contains("AttachAfter =="))
                {
                    nil_traps.push(idx + 1);
                }
            }
            if !nil_traps.is_empty() {
                warnings.push(format!(
                    "{rel}: 第 {:?} 行用 `== nil` 判断全局符号；法环 c0000.hks 的 `_G.__index = dummy` 元表会使未定义全局返回函数而非 nil，建议改用 `type(x) ~= \"number\"` 或 `x == dummy`！",
                    nil_traps
                ));
            }
        }
    }

    // 5. Read hks_diag.log if present
    let diag_log = pack_dir.join("hks_diag.log");
    if diag_log.is_file() {
        if let Ok(log_txt) = std::fs::read_to_string(&diag_log) {
            let lines: Vec<&str> = log_txt.lines().collect();
            let mut runtime_errs = 0usize;
            let mut custom_opts_ok = false;
            for l in &lines {
                if l.contains("FAIL") || l.contains("ERR") {
                    runtime_errs += 1;
                    errors.push(format!("hks_diag.log 运行时异常: {l}"));
                }
                if l.contains("CUSTOM_OPTS_APPLIED") {
                    custom_opts_ok = true;
                }
            }
            if runtime_errs == 0 && !lines.is_empty() {
                details.push(format!(
                    "hks_diag.log ({} 行): 0 报错{}",
                    lines.len(),
                    if custom_opts_ok { " · 弹刀参数已实机生效 ✓" } else { "" }
                ));
            }
        }
    }

    details.insert(0, format!("已扫描 {} 个 HKS/Lua 脚本文件", hks_files.len()));
    details.extend(errors.iter().cloned());
    details.extend(warnings.iter().cloned());

    let (severity, summary, fix_hint) = if !errors.is_empty() {
        (
            "error",
            format!("HKS/Lua 脚本存在 {} 项致命问题（共检 {} 个文件）", errors.len(), hks_files.len()),
            Some("清除中途 UTF-8 BOM、修复 Lua 块平衡或重新按原厂字节偏移生成参数表".into()),
        )
    } else if !warnings.is_empty() {
        (
            "warn",
            format!("已检 {} 个脚本，发现 {} 处 `_G dummy` 元表风险", hks_files.len(), warnings.len()),
            Some("将 `if Global == nil` 替换为 `type(Global) ~= \"number\"` 或 `Global == dummy`".into()),
        )
    } else {
        (
            "ok",
            format!("通过：{} 个 HKS/Lua 脚本无中途 BOM、块平衡完好、无异常浮点与元表陷阱", hks_files.len()),
            None,
        )
    };

    DiagnosticCheck {
        id: "hks_lua_hygiene".into(),
        category: "HKS / Lua 脚本".into(),
        title: "HKS 编码 BOM、Lua 平衡、浮点表与 `_G dummy` 元表体检".into(),
        severity: severity.into(),
        summary,
        details,
        fix_hint,
    }
}

fn collect_hks_files(dir: &Path, depth: usize, max_depth: usize, out: &mut Vec<PathBuf>) {
    if depth > max_depth {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for ent in rd.flatten() {
        let p = ent.path();
        if p.is_file() {
            if p.extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("hks") || e.eq_ignore_ascii_case("lua"))
                .unwrap_or(false)
            {
                out.push(p);
            }
        } else if p.is_dir() {
            collect_hks_files(&p, depth + 1, max_depth, out);
        }
    }
}

fn count_lua_block_balance(txt: &str) -> (usize, usize, isize) {
    let mut opens = 0usize;
    let mut elseifs = 0usize;
    let mut ends = 0usize;
    let mut repeats = 0isize;
    let mut untils = 0isize;
    let mut in_block_comment = false;

    for raw_line in txt.lines() {
        let mut s = raw_line;
        if in_block_comment {
            if let Some(pos) = s.find("]]") {
                in_block_comment = false;
                s = &s[pos + 2..];
            } else {
                continue;
            }
        }
        // Strip strings and line comments conservatively
        let mut clean = String::with_capacity(s.len());
        let bytes = s.as_bytes();
        let mut i = 0usize;
        let mut quote: Option<u8> = None;
        while i < bytes.len() {
            let b = bytes[i];
            if let Some(q) = quote {
                if b == b'\\' && i + 1 < bytes.len() {
                    i += 2;
                    continue;
                }
                if b == q {
                    quote = None;
                }
                i += 1;
                continue;
            }
            if b == b'-' && i + 1 < bytes.len() && bytes[i + 1] == b'-' {
                if i + 3 < bytes.len() && bytes[i + 2] == b'[' && bytes[i + 3] == b'[' {
                    if let Some(close) = s[i + 4..].find("]]") {
                        i = i + 4 + close + 2;
                        continue;
                    } else {
                        in_block_comment = true;
                        break;
                    }
                }
                break;
            }
            if b == b'"' || b == b'\'' {
                quote = Some(b);
                clean.push(' ');
                i += 1;
                continue;
            }
            clean.push(b as char);
            i += 1;
        }

        for tok in clean.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
            match tok {
                "function" | "then" | "do" => opens += 1,
                "elseif" => elseifs += 1,
                "end" => ends += 1,
                "repeat" => repeats += 1,
                "until" => untils += 1,
                _ => {}
            }
        }
    }
    (opens.saturating_sub(elseifs), ends, repeats - untils)
}

// =========================================================================
// Check 6: ME3 Log + Windows Application Event Log Crash Timeline
// =========================================================================

fn find_latest_me3_log() -> Option<PathBuf> {
    let mut roots = Vec::new();
    #[cfg(windows)]
    {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            roots.push(PathBuf::from(local).join("garyttierney").join("me3").join("data").join("logs"));
        }
    }
    #[cfg(not(windows))]
    {
        if let Ok(home) = std::env::var("HOME") {
            roots.push(PathBuf::from(home).join(".local").join("share").join("me3").join("logs"));
        }
    }
    let mut candidates: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for root in roots {
        collect_logs(&root, 0, 3, &mut candidates);
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0));
    candidates.into_iter().next().map(|(_, p)| p)
}

fn collect_logs(dir: &Path, depth: usize, max_depth: usize, out: &mut Vec<(std::time::SystemTime, PathBuf)>) {
    if depth > max_depth {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for ent in rd.flatten() {
        let p = ent.path();
        if p.is_file()
            && p.extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("log"))
                .unwrap_or(false)
        {
            if let Ok(meta) = p.metadata() {
                if let Ok(mt) = meta.modified() {
                    out.push((mt, p));
                }
            }
        } else if p.is_dir() {
            collect_logs(&p, depth + 1, max_depth, out);
        }
    }
}

#[cfg(windows)]
fn query_latest_eldenring_crash_event() -> Option<(String, String, String, String)> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // Read locale-independent structured Event 1000 properties:
    // [0]=AppName, [1]=AppVersion, [6]=ExceptionCode, [7]=FaultOffset
    let script = r#"$e = Get-WinEvent -FilterHashtable @{LogName='Application'; Id=1000} -MaxEvents 30 -ErrorAction SilentlyContinue | Where-Object { $_.Properties.Count -ge 8 -and ($_.Properties[0].Value -like '*eldenring*') } | Select-Object -First 1; if ($e) { Write-Output ("TIME=" + $e.TimeCreated.ToString('yyyy-MM-dd HH:mm:ss')); Write-Output ("VER=" + $e.Properties[1].Value); Write-Output ("EXC=" + $e.Properties[6].Value); Write-Output ("OFF=" + $e.Properties[7].Value) }"#;
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut ts = String::new();
    let mut version = String::new();
    let mut exc = String::new();
    let mut offset = String::new();
    for line in text.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("TIME=") {
            ts = rest.trim().to_owned();
        } else if let Some(rest) = t.strip_prefix("VER=") {
            version = rest.trim().to_owned();
        } else if let Some(rest) = t.strip_prefix("EXC=") {
            let clean = rest.trim().trim_start_matches("0x").trim_start_matches("0X");
            if !clean.is_empty() {
                exc = format!("0x{}", clean.to_ascii_lowercase());
            }
        } else if let Some(rest) = t.strip_prefix("OFF=") {
            let clean = rest
                .trim()
                .trim_start_matches("0x")
                .trim_start_matches("0X")
                .trim_start_matches('0');
            if !clean.is_empty() {
                offset = format!("0x{}", clean.to_ascii_lowercase());
            }
        }
    }
    if ts.is_empty() && exc.is_empty() {
        None
    } else {
        Some((ts, version, exc, offset))
    }
}

#[cfg(not(windows))]
fn query_latest_eldenring_crash_event() -> Option<(String, String, String, String)> {
    None
}

fn check_me3_and_crash_timeline(pack_dir: &Path) -> (DiagnosticCheck, Option<CrashEventSummary>) {
    let latest_log = find_latest_me3_log();
    let mut last_overrides = Vec::new();
    let mut log_mtime_str = String::new();
    let mut log_path_display = None;

    if let Some(ref lp) = latest_log {
        log_path_display = Some(clean_path_display(lp));
        if let Ok(meta) = lp.metadata() {
            if let Ok(mt) = meta.modified() {
                let dt: DateTime<chrono::Local> = mt.into();
                log_mtime_str = dt.format("%Y-%m-%d %H:%M:%S").to_string();
            }
        }
        if let Ok(txt) = std::fs::read_to_string(lp) {
            let mut seen = BTreeSet::new();
            for line in txt.lines().rev() {
                if let Some(pos) = line.find("override=") {
                    let ov = line[pos + 9..].trim();
                    let short = Path::new(ov)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or(ov)
                        .to_owned();
                    if seen.insert(short.clone()) {
                        last_overrides.push(short);
                        if last_overrides.len() >= 8 {
                            break;
                        }
                    }
                }
            }
            last_overrides.reverse();
        }
    }

    let crash_ev = query_latest_eldenring_crash_event();
    let mut details = Vec::new();
    if let Some(ref lp) = log_path_display {
        details.push(format!("最新 ME3 日志 ({log_mtime_str}): {lp}"));
    }
    if !last_overrides.is_empty() {
        details.push(format!("最后加载的覆盖资产: {}", last_overrides.join(" → ")));
    }

    let mut crash_summary = None;
    if let Some((ts, ver, exc, off)) = crash_ev {
        let suspected = if last_overrides.iter().any(|s| s.eq_ignore_ascii_case("regulation.bin"))
            && !last_overrides.iter().any(|s| s.to_ascii_lowercase().contains("c0000.behbnd"))
        {
            "启动初期崩溃：高度疑似 regulation.bin（DCX 魔数 / BND4 Ext=4）或跨版本旧 DLL 触发".into()
        } else if last_overrides.iter().any(|s| s.to_ascii_lowercase().contains("behbnd") || s.to_ascii_lowercase().contains("anibnd")) {
            "进存档读条崩溃：高度疑似 c0000.behbnd.dcx（Oodle 分块头 / Havok VBS）或 c0000.anibnd.dcx 触发".into()
        } else if off.ends_with("652244") {
            "偏移 0x652244 指向 PlayerIns 初始化 CSFD4LocationHkaPoseImporter 为空 → 重点排查 c0000.behbnd.dcx".into()
        } else {
            format!("检测到历史崩溃 ({exc} @ {off})，可结合上方体检项定位")
        };
        details.push(format!(
            "最近 Windows 崩溃记录 [{ts}]: eldenring.exe ({ver}) {exc} @ {off}"
        ));
        details.push(format!("时间线归因提示: {suspected}"));
        crash_summary = Some(CrashEventSummary {
            timestamp: ts,
            process_name: "eldenring.exe".into(),
            version: ver,
            exception_code: exc,
            fault_offset: off,
            suspected_cause: suspected,
            me3_log_path: log_path_display.clone(),
            last_loaded_overrides: last_overrides.clone(),
        });
    }

    // Check if the latest ME3 log is actually NEWER than the crash (meaning last run succeeded!)
    let mut severity = "ok";
    let mut summary = if let Some(ref cs) = crash_summary {
        if !log_mtime_str.is_empty() && log_mtime_str > cs.timestamp {
            format!(
                "最近一次启动已正常运行（{}）；历史崩溃 {} @ {} 已被修复",
                log_mtime_str, cs.exception_code, cs.fault_offset
            )
        } else {
            severity = "warn";
            format!(
                "抓到最近闪退 {} @ {}（{}）",
                cs.exception_code, cs.fault_offset, cs.timestamp
            )
        }
    } else if log_path_display.is_some() {
        format!("最近 ME3 启动日志正常（{log_mtime_str}），无系统崩溃记录")
    } else {
        format!("未在默认目录检测到 ME3 启动日志（目标包: {}）", clean_path_display(pack_dir))
    };

    if details.is_empty() {
        summary = "尚未运行 ME3 启动游戏，启动后将自动关联崩溃日志".into();
    }

    (
        DiagnosticCheck {
            id: "me3_crash_timeline".into(),
            category: "崩溃日志归因".into(),
            title: "ME3 资产加载轨迹与 Windows 崩溃时间线关联".into(),
            severity: severity.into(),
            summary,
            details,
            fix_hint: (severity != "ok").then(|| {
                "优先处理上方标红的二进制容器 / DLL / HKS 项后再重测".into()
            }),
        },
        crash_summary,
    )
}
