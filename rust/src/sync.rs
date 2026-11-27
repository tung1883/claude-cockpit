// Copy plugins / skills / MCP servers between profiles. Ported from
// syncProfiles/profileInventory in src/cli.js.
use crate::{paths, profiles, ui};
use anyhow::{bail, Result};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

fn read_json(file: &Path) -> Result<Value> {
    if !file.exists() {
        return Ok(Value::Object(Map::new()));
    }
    let raw = std::fs::read_to_string(file)?;
    if raw.trim().is_empty() {
        return Ok(Value::Object(Map::new()));
    }
    serde_json::from_str(&raw).map_err(|e| anyhow::anyhow!("Refusing to sync: {} is not valid JSON: {e}", file.display()))
}

fn write_json(file: &Path, value: &Value) -> Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(file, format!("{}\n", serde_json::to_string_pretty(value)?))?;
    Ok(())
}

fn copy_dir(src: &Path, dst: &Path) -> bool {
    if !src.exists() {
        return false;
    }
    let _ = std::fs::create_dir_all(dst);
    copy_dir_recursive(src, dst).is_ok()
}

pub(crate) fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let target = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &target)?;
        } else {
            // Windows blocks symlink creation without elevation; a plain
            // metadata-following copy sidesteps that entirely.
            if let Ok(meta) = std::fs::metadata(&target) {
                let mut permissions = meta.permissions();
                if permissions.readonly() {
                    #[allow(clippy::permissions_set_readonly_false)]
                    permissions.set_readonly(false);
                    std::fs::set_permissions(&target, permissions)?;
                }
            }
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// The object under `key`, made if it is not there (or is something else).
fn object<'a>(value: &'a mut Value, key: &str) -> &'a mut Map<String, Value> {
    if !value.is_object() {
        *value = Value::Object(Map::new());
    }
    let map = value.as_object_mut().expect("made an object above");
    let entry = map.entry(key).or_insert_with(|| Value::Object(Map::new()));
    if !entry.is_object() {
        *entry = Value::Object(Map::new());
    }
    entry.as_object_mut().expect("made an object above")
}

/// `path` moved from under `from` to under `to`; None if it is not under `from`.
fn rebased(path: &str, from: &Path, to: &Path) -> Option<PathBuf> {
    let plain = |p: &str| p.replace('\\', "/");
    let (path, mut root) = (plain(path), plain(&from.to_string_lossy()));
    root = format!("{}/", root.trim_end_matches('/'));
    let head = path.get(..root.len())?;
    let same = if cfg!(windows) { head.eq_ignore_ascii_case(&root) } else { head == root };
    let rest: Vec<&str> = path[root.len()..].split('/').filter(|part| !part.is_empty()).collect();
    (same && !rest.is_empty() && !rest.contains(&"..")).then(|| rest.iter().fold(to.to_path_buf(), |at, part| at.join(part)))
}

/// Where a plugin record says its files are, brought over to the target: files
/// kept inside the source account are copied and the record pointed at the
/// copy. Anything kept elsewhere, such as a local folder, stays shared.
fn bring_over(record: &mut Value, key: &str, from: &Path, to: &Path, copies: &mut Vec<(PathBuf, PathBuf)>) {
    let Some(old) = record.get(key).and_then(Value::as_str).map(str::to_string) else { return };
    if let Some(new) = rebased(&old, from, to) {
        record[key] = Value::String(new.to_string_lossy().into_owned());
        copies.push((PathBuf::from(old), new));
    }
}

/// Adds the plugins `ids` of the account in `src` to the one in `dst`. What
/// the target already has stays: its records are added to, never replaced by
/// the source's. Nothing is changed if a file cannot be read or the two
/// accounts mean different things by a marketplace's name.
fn copy_plugins(src: &Path, dst: &Path, ids: &[&String]) -> Result<()> {
    let (from, to) = (src.join("plugins"), dst.join("plugins"));
    let installed = read_json(&from.join("installed_plugins.json"))?;
    let markets = read_json(&from.join("known_marketplaces.json"))?;
    let settings = read_json(&src.join("settings.json"))?;
    let mut their_installed = read_json(&to.join("installed_plugins.json"))?;
    let mut their_markets = read_json(&to.join("known_marketplaces.json"))?;
    let mut their_settings = read_json(&dst.join("settings.json"))?;
    let mut copies = Vec::new();
    let (mut records_changed, mut markets_changed) = (false, false);

    for id in ids {
        let market = id.rsplit_once('@').map(|(_, market)| market);
        // Plugins built into Claude Code have no records: turning them on is all.
        let records = installed.get("plugins").and_then(|p| p.get(id.as_str())).and_then(Value::as_array);
        if let Some(records) = records {
            let mut records = records.clone();
            for record in &mut records {
                bring_over(record, "installPath", &from, &to, &mut copies);
            }
            let theirs = object(&mut their_installed, "plugins");
            // An install of theirs for another scope or project stays.
            let place = |r: &Value| (r.get("scope").cloned(), r.get("projectPath").cloned());
            let kept: Vec<Value> = theirs.get(id.as_str()).and_then(Value::as_array).into_iter().flatten().filter(|old| !records.iter().any(|new| place(new) == place(old))).cloned().collect();
            records.extend(kept);
            theirs.insert((*id).clone(), Value::Array(records));
            records_changed = true;
        }
        let Some(market) = market else { continue };
        if let Some(mine) = markets.get(market) {
            match their_markets.get(market) {
                Some(theirs) if theirs.get("source") != mine.get("source") => {
                    bail!("Both accounts have a plugin marketplace called '{market}', from different places, so nothing was copied. Remove or rename one of them in Claude Code first.");
                }
                Some(_) => {}
                None => {
                    let mut mine = mine.clone();
                    bring_over(&mut mine, "installLocation", &from, &to, &mut copies);
                    if !their_markets.is_object() {
                        their_markets = Value::Object(Map::new());
                    }
                    their_markets[market] = mine;
                    markets_changed = true;
                }
            }
        }
        if let Some(extra) = settings.get("extraKnownMarketplaces").and_then(|m| m.get(market)) {
            object(&mut their_settings, "extraKnownMarketplaces").entry(market).or_insert_with(|| extra.clone());
        }
    }
    for id in ids {
        let enabled = settings.get("enabledPlugins").and_then(|e| e.get(id.as_str())).cloned().unwrap_or(Value::Bool(true));
        object(&mut their_settings, "enabledPlugins").insert((*id).clone(), enabled);
    }

    // The files first, so no record names something that is not there.
    for (old, new) in &copies {
        if !old.is_dir() {
            bail!("A plugin's files are missing: {}. Reinstall it in the account you are copying from.", old.display());
        }
        copy_dir_recursive(old, new).map_err(|e| anyhow::anyhow!("Could not copy {}: {e}", old.display()))?;
    }
    if records_changed {
        if their_installed.get("version").is_none() {
            their_installed["version"] = installed.get("version").cloned().unwrap_or_else(|| Value::from(2));
        }
        write_json(&to.join("installed_plugins.json"), &their_installed)?;
    }
    if markets_changed {
        write_json(&to.join("known_marketplaces.json"), &their_markets)?;
    }
    write_json(&dst.join("settings.json"), &their_settings)
}

pub struct Inventory {
    pub plugins: Vec<String>,
    pub skills: Vec<String>,
    pub mcp: Vec<String>,
}

pub fn profile_inventory(name: &str) -> Inventory {
    let dir = paths::profile_dir(name);
    let settings = read_json(&dir.join("settings.json")).unwrap_or(Value::Null);
    let claude_json = read_json(&dir.join(".claude.json")).unwrap_or(Value::Null);
    let mut plugins: Vec<String> = settings
        .get("enabledPlugins")
        .and_then(|v| v.as_object())
        .map(|o| o.iter().filter(|(_, v)| v.as_bool().unwrap_or(true)).map(|(k, _)| k.clone()).collect())
        .unwrap_or_default();
    plugins.sort();
    let mut skills: Vec<String> = std::fs::read_dir(dir.join("skills"))
        .map(|e| e.flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().to_string()).collect())
        .unwrap_or_default();
    skills.sort();
    let mut mcp: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    if let Some(o) = claude_json.get("mcpServers").and_then(|v| v.as_object()) {
        mcp.extend(o.keys().cloned());
    }
    if let Some(o) = settings.get("mcpServers").and_then(|v| v.as_object()) {
        mcp.extend(o.keys().cloned());
    }
    Inventory { plugins, skills, mcp: mcp.into_iter().collect() }
}

/// What to copy for one kind: every available item, or a specific subset.
pub enum Selection {
    All,
    Some(Vec<String>),
}

fn pick<'a>(sel: &Selection, available: &'a [String]) -> Vec<&'a String> {
    match sel {
        Selection::All => available.iter().collect(),
        Selection::Some(names) => available.iter().filter(|a| names.contains(a)).collect(),
    }
}

#[derive(Default)]
pub struct SyncSpec {
    pub plugins: Option<Selection>,
    pub skills: Option<Selection>,
    pub mcp: Option<Selection>,
}

pub fn sync_profiles(from_name: &str, to_name: &str, spec: SyncSpec) -> Result<()> {
    let from = profiles::get_profile(from_name)?;
    let to = profiles::get_profile(to_name)?;
    if from.name == to.name {
        bail!("Source and target are the same profile.");
    }
    if spec.plugins.is_none() && spec.skills.is_none() && spec.mcp.is_none() {
        bail!("Nothing selected to sync.");
    }

    let inv = profile_inventory(&from.name);
    let src = paths::profile_dir(&from.name);
    let dst = paths::profile_dir(&to.name);
    let src_settings = src.join("settings.json");
    let dst_settings = dst.join("settings.json");

    if let Some(sel) = &spec.plugins {
        let ids = pick(sel, &inv.plugins);
        copy_plugins(&src, &dst, &ids)?;
        println!("{}", ui::color::green(&format!("Synced {} plugin{}", ids.len(), if ids.len() == 1 { "" } else { "s" })));
    }

    if let Some(sel) = &spec.skills {
        let names = pick(sel, &inv.skills);
        let mut n = 0;
        for name in &names {
            if copy_dir(&src.join("skills").join(name), &dst.join("skills").join(name)) {
                n += 1;
            }
        }
        println!("{}", ui::color::green(&format!("Synced {n} skill{}", if n == 1 { "" } else { "s" })));
    }

    if let Some(sel) = &spec.mcp {
        let names = pick(sel, &inv.mcp);
        let sc = read_json(&src.join(".claude.json"))?;
        let mut dc = read_json(&dst.join(".claude.json"))?;
        let s = read_json(&src_settings)?;
        let mut d = read_json(&dst_settings)?;
        let dc_obj = dc.as_object_mut().unwrap();
        let mut dc_mcp = dc_obj.get("mcpServers").and_then(|v| v.as_object()).cloned().unwrap_or_default();
        let sc_mcp = sc.get("mcpServers").and_then(|v| v.as_object()).cloned().unwrap_or_default();
        let d_obj = d.as_object_mut().unwrap();
        let mut d_mcp = d_obj.get("mcpServers").and_then(|v| v.as_object()).cloned().unwrap_or_default();
        let s_mcp = s.get("mcpServers").and_then(|v| v.as_object()).cloned().unwrap_or_default();
        for name in &names {
            if let Some(v) = sc_mcp.get(*name) {
                dc_mcp.insert((*name).clone(), v.clone());
            }
            if let Some(v) = s_mcp.get(*name) {
                d_mcp.insert((*name).clone(), v.clone());
            }
        }
        dc_obj.insert("mcpServers".into(), Value::Object(dc_mcp));
        d_obj.insert("mcpServers".into(), Value::Object(d_mcp));
        write_json(&dst.join(".claude.json"), &dc)?;
        write_json(&dst_settings, &d)?;
        println!("{}", ui::color::green(&format!("Synced {} MCP server{}", names.len(), if names.len() == 1 { "" } else { "s" })));
    }

    println!("{}", ui::color::dim("Restart Claude Code in the target profile to pick these up."));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// An account with the plugins `ids` installed the way Claude Code records
    /// a downloaded one.
    fn account(root: &Path, name: &str, ids: &[&str], source: &str) -> PathBuf {
        let dir = root.join(name);
        let (mut installed, mut markets, mut enabled) = (Map::new(), Map::new(), Map::new());
        for id in ids {
            let (plugin, market) = id.rsplit_once('@').unwrap();
            let files = dir.join("plugins").join("cache").join(market).join(plugin).join("1.0.0");
            let clone = dir.join("plugins").join("marketplaces").join(market);
            std::fs::create_dir_all(&files).unwrap();
            std::fs::create_dir_all(&clone).unwrap();
            std::fs::write(files.join("plugin.json"), plugin).unwrap();
            std::fs::write(clone.join("marketplace.json"), market).unwrap();
            installed.insert(id.to_string(), json!([{"scope": "user", "installPath": files, "version": "1.0.0"}]));
            markets.insert(market.to_string(), json!({"source": {"source": "git", "url": format!("{source}/{market}")}, "installLocation": clone}));
            enabled.insert(id.to_string(), Value::Bool(true));
        }
        write_json(&dir.join("plugins/installed_plugins.json"), &json!({"version": 2, "plugins": installed})).unwrap();
        write_json(&dir.join("plugins/known_marketplaces.json"), &Value::Object(markets)).unwrap();
        write_json(&dir.join("settings.json"), &json!({"theme": name, "enabledPlugins": enabled, "extraKnownMarketplaces": {"unrelated": {}}})).unwrap();
        dir
    }

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cockpit-sync-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn copied_plugins_are_added_to_what_the_target_has() {
        let root = temp("merge");
        let src = account(&root, "from", &["greet@shared", "extra@shared"], "https://a");
        let dst = account(&root, "to", &["mine@own"], "https://a");
        let chosen = "greet@shared".to_string();
        // twice, with a read-only file as a clone has, to copy over what is there
        let locked = src.join("plugins/marketplaces/shared/marketplace.json");
        let mut permissions = std::fs::metadata(&locked).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&locked, permissions).unwrap();
        copy_plugins(&src, &dst, &[&chosen]).unwrap();
        copy_plugins(&src, &dst, &[&chosen]).unwrap();
        let installed = read_json(&dst.join("plugins/installed_plugins.json")).unwrap();
        let ids: Vec<&String> = installed["plugins"].as_object().unwrap().keys().collect();
        assert_eq!(ids, ["greet@shared", "mine@own"], "its own stays, and only the chosen one comes");
        assert_eq!(installed["plugins"]["greet@shared"].as_array().unwrap().len(), 1);
        let markets = read_json(&dst.join("plugins/known_marketplaces.json")).unwrap();
        for path in [&installed["plugins"]["greet@shared"][0]["installPath"], &markets["shared"]["installLocation"], &markets["own"]["installLocation"]] {
            let path = Path::new(path.as_str().unwrap());
            assert!(path.starts_with(&dst) && path.is_dir(), "{} is the target's own", path.display());
        }
        assert!(!dst.join("plugins/cache/shared/extra").exists());
        let settings = read_json(&dst.join("settings.json")).unwrap();
        assert_eq!(settings["theme"], "to");
        assert_eq!(settings["enabledPlugins"], json!({"greet@shared": true, "mine@own": true}));
        assert_eq!(settings["extraKnownMarketplaces"], json!({"unrelated": {}}));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn nothing_changes_when_a_marketplace_name_means_two_things_or_files_are_gone() {
        let root = temp("clash");
        let src = account(&root, "from", &["greet@shared"], "https://a");
        let dst = account(&root, "to", &["mine@shared"], "https://b");
        let snapshot = || ["settings.json", "plugins/installed_plugins.json", "plugins/known_marketplaces.json"].map(|f| std::fs::read_to_string(dst.join(f)).unwrap());
        let before = snapshot();
        let chosen = "greet@shared".to_string();
        assert!(copy_plugins(&src, &dst, &[&chosen]).unwrap_err().to_string().contains("different places"));
        assert_eq!(snapshot(), before);
        let other = account(&root, "other", &["mine@own"], "https://a");
        std::fs::remove_dir_all(src.join("plugins/cache")).unwrap();
        let before = std::fs::read_to_string(other.join("plugins/installed_plugins.json")).unwrap();
        assert!(copy_plugins(&src, &other, &[&chosen]).unwrap_err().to_string().contains("missing"));
        assert_eq!(std::fs::read_to_string(other.join("plugins/installed_plugins.json")).unwrap(), before);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn only_paths_inside_the_source_are_moved() {
        let (from, to) = (Path::new("C:\\a\\from\\plugins"), Path::new("D:\\to"));
        let moved = rebased("C:/a/from/plugins/cache/m/p", from, to).unwrap();
        assert_eq!(moved, to.join("cache").join("m").join("p"));
        for outside in ["C:\\a\\from\\plugins-else\\x", "C:\\elsewhere\\x", "C:\\a\\from\\plugins", "C:\\a\\from\\plugins\\..\\x", ""] {
            assert!(rebased(outside, from, to).is_none(), "{outside}");
        }
    }
}
