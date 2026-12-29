use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EntryKind {
    Vsd,
    Vsdpkg,
}

impl EntryKind {
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?;
        if ext.eq_ignore_ascii_case("vsd") {
            Some(Self::Vsd)
        } else if ext.eq_ignore_ascii_case("vsdpkg") {
            Some(Self::Vsdpkg)
        } else {
            None
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Vsd => ".vsd",
            Self::Vsdpkg => ".vsdpkg",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LibraryEntry {
    pub title: String,
    pub path: PathBuf,
    pub kind: EntryKind,
    pub tick_hz: u32,
    pub sky: String,
    pub parts_count: usize,
    pub entities_count: usize,
    pub wasm_bytes: usize,
    pub verdict: Option<String>,
    pub last_verify_summary: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct LibraryFile {
    entries: Vec<LibraryEntry>,
}

/// Persistent desktop game/mod library stored at `~/.vsdbox/library.json`.
#[derive(Debug, Clone)]
pub struct GameLibrary {
    pub store_path: PathBuf,
    pub mods_dir: PathBuf,
    pub entries: Vec<LibraryEntry>,
}

impl GameLibrary {
    pub fn default_root_dir() -> PathBuf {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(".vsdbox");
        }
        if let Ok(home) = std::env::var("USERPROFILE") {
            return PathBuf::from(home).join(".vsdbox");
        }
        PathBuf::from(".vsdbox")
    }

    pub fn load_or_init() -> Self {
        let root = Self::default_root_dir();
        Self::load_from_root(root, true)
    }

    pub fn load_from_root(root: PathBuf, auto_discover: bool) -> Self {
        let store_path = root.join("library.json");
        let mods_dir = root.join("mods");
        let mut entries = if let Ok(raw) = std::fs::read_to_string(&store_path) {
            serde_json::from_str::<LibraryFile>(&raw)
                .map(|f| f.entries)
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        // Prune missing files so the library stays clean
        entries.retain(|e| e.path.exists());

        let mut lib = Self {
            store_path,
            mods_dir,
            entries,
        };

        if auto_discover {
            // Always pick up every bundled example (new ones appear automatically).
            let mut added = lib.scan_examples();
            if lib.mods_dir.exists() {
                added += lib.scan_directory(&lib.mods_dir.clone());
            }
            if added > 0 {
                let _ = lib.save();
            }
        }

        lib
    }

    /// Candidate `examples/` folders: CWD, next to (or above) the executable, and the source tree.
    pub fn example_dirs() -> Vec<PathBuf> {
        let mut candidates = vec![PathBuf::from("examples")];
        if let Ok(exe) = std::env::current_exe() {
            for anc in exe.ancestors().skip(1).take(5) {
                candidates.push(anc.join("examples"));
            }
        }
        if let Some(manifest) = option_env!("CARGO_MANIFEST_DIR") {
            candidates.push(PathBuf::from(manifest).join("..").join("..").join("examples"));
        }
        let mut out: Vec<PathBuf> = Vec::new();
        for c in candidates {
            if !c.is_dir() {
                continue;
            }
            let canon = std::fs::canonicalize(&c).unwrap_or(c);
            if !out.contains(&canon) {
                out.push(canon);
            }
        }
        out
    }

    /// Add every example game (single files + multi-file project folders) not yet in the library.
    pub fn scan_examples(&mut self) -> usize {
        Self::example_dirs()
            .iter()
            .map(|d| self.scan_directory(d))
            .sum()
    }

    pub fn save(&self) -> Result<(), String> {
        if let Some(parent) = self.store_path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create library dir: {}", e))?;
        }
        let payload = LibraryFile {
            entries: self.entries.clone(),
        };
        let json = serde_json::to_string_pretty(&payload)
            .map_err(|e| format!("failed to serialize library: {}", e))?;
        std::fs::write(&self.store_path, json)
            .map_err(|e| format!("failed to write '{}': {}", self.store_path.display(), e))
    }

    /// Add a single `.vsd`/`.vsdpkg` file OR scan a directory of games/mods.
    /// Returns `(added_count, last_index)`.
    pub fn add_path(&mut self, raw_path: &Path) -> Result<(usize, usize), String> {
        let trimmed_str = raw_path.to_string_lossy().trim().trim_matches('"').trim_matches('\'').to_string();
        if trimmed_str.is_empty() {
            return Err("Path cannot be empty".to_string());
        }
        let expanded = if let Some(rest) = trimmed_str.strip_prefix("~/") {
            if let Ok(home) = std::env::var("HOME") {
                PathBuf::from(home).join(rest)
            } else {
                PathBuf::from(&trimmed_str)
            }
        } else {
            PathBuf::from(&trimmed_str)
        };

        if !expanded.exists() {
            return Err(format!("Path does not exist: {}", expanded.display()));
        }

        if expanded.is_dir() {
            let count = self.scan_directory(&expanded);
            if count == 0 {
                return Err(format!("No new .vsd or .vsdpkg files found in {}", expanded.display()));
            }
            let _ = self.save();
            let last = self.entries.len().saturating_sub(1);
            return Ok((count, last));
        }

        let canonical = std::fs::canonicalize(&expanded).unwrap_or(expanded);
        if let Some(existing_idx) = self.entries.iter().position(|e| e.path == canonical) {
            self.entries[existing_idx] = inspect_file_entry(&canonical)?;
            let _ = self.save();
            return Ok((0, existing_idx));
        }

        let entry = inspect_file_entry(&canonical)?;
        self.entries.push(entry);
        let idx = self.entries.len() - 1;
        let _ = self.save();
        Ok((1, idx))
    }

    /// Scan a directory for `.vsd` / `.vsdpkg` files not yet in the library. Sub-folders are
    /// treated as multi-file projects when they contain `main.vsd` (or `<folder>.vsd`).
    pub fn scan_directory(&mut self, dir: &Path) -> usize {
        let existing: HashSet<PathBuf> = self.entries.iter().map(|e| e.path.clone()).collect();
        let found = collect_game_files(dir);

        let mut added = 0usize;
        for p in found {
            let canonical = std::fs::canonicalize(&p).unwrap_or(p);
            if existing.contains(&canonical) {
                continue;
            }
            if let Ok(entry) = inspect_file_entry(&canonical) {
                self.entries.push(entry);
                added += 1;
            }
        }
        added
    }

    pub fn remove_entry(&mut self, idx: usize) -> Option<LibraryEntry> {
        if idx >= self.entries.len() {
            return None;
        }
        let removed = self.entries.remove(idx);
        let _ = self.save();
        Some(removed)
    }

    /// Run Layer 1 + Layer 2 verification on `entries[idx]` and persist the verdict.
    pub fn verify_entry(&mut self, idx: usize) -> Result<String, String> {
        let Some(entry) = self.entries.get(idx).cloned() else {
            return Err("No game selected".to_string());
        };
        let t0 = Instant::now();
        let (game, compile_ms) = match entry.kind {
            EntryKind::Vsd => {
                let g = vsdbox_dsl::compile_file(&entry.path).map_err(|diags| {
                    let msg = diags
                        .first()
                        .map(|d| format!("[{}] L{:?}: {}", d.code, d.line, d.message))
                        .unwrap_or_else(|| "compile failed".to_string());
                    if let Some(slot) = self.entries.get_mut(idx) {
                        slot.verdict = Some("FAIL".to_string());
                        slot.last_error = Some(msg.clone());
                    }
                    let _ = self.save();
                    msg
                })?;
                (g, t0.elapsed().as_millis() as u64)
            }
            EntryKind::Vsdpkg => {
                let bytes = std::fs::read(&entry.path)
                    .map_err(|e| format!("Read error: {}", e))?;
                let (_manifest, g, _glb) = vsdbox_dsl::pkg::unpack_vsdpkg(&bytes)
                    .map_err(|e| format!("Unpack error: {}", e))?;
                (g, t0.elapsed().as_millis() as u64)
            }
        };

        let rep = vsdbox_sim::verify_game(&game, compile_ms);
        let sc_pass = rep.scenarios.iter().filter(|s| s.status == "PASS").count();
        let sc_total = rep.scenarios.len();
        let fz_pass: u32 = rep.fuzz.iter().map(|f| f.passed).sum();
        let fz_total: u32 = rep.fuzz.iter().map(|f| f.runs).sum();
        let summary = format!(
            "{} | compile {}ms, sim {}ms | scenarios {}/{} | fuzz {}/{}",
            rep.verdict, rep.compile_ms, rep.sim_ms, sc_pass, sc_total, fz_pass, fz_total
        );
        let first_err = rep
            .scenarios
            .iter()
            .find_map(|s| s.error.as_ref().map(|e| format!("[{}] {}", e.code, e.details)));

        if let Some(slot) = self.entries.get_mut(idx) {
            slot.title = game.world.title.clone();
            slot.tick_hz = game.world.tick_hz;
            slot.sky = game.world.sky.clone();
            slot.parts_count = game.parts.len();
            slot.entities_count = game.entities.len();
            slot.wasm_bytes = game.wasm.len();
            slot.verdict = Some(rep.verdict.clone());
            slot.last_verify_summary = Some(summary.clone());
            slot.last_error = first_err;
        }
        let _ = self.save();
        Ok(summary)
    }

    /// Pack a `.vsd` entry into a verified `.vsdpkg` cartridge alongside the source file.
    pub fn pack_entry(&mut self, idx: usize) -> Result<PathBuf, String> {
        let Some(entry) = self.entries.get(idx).cloned() else {
            return Err("No game selected".to_string());
        };
        if entry.kind != EntryKind::Vsd {
            return Err("Entry is already a .vsdpkg cartridge".to_string());
        }
        let t0 = Instant::now();
        let game = vsdbox_dsl::compile_file(&entry.path).map_err(|diags| {
            diags
                .first()
                .map(|d| format!("[{}] {}", d.code, d.message))
                .unwrap_or_else(|| "compile failed".to_string())
        })?;
        let rep = vsdbox_sim::verify_game(&game, t0.elapsed().as_millis() as u64);
        if rep.verdict != "PASS" {
            return Err("Verification failed — fix contracts before packing".to_string());
        }
        let scenario_hashes: std::collections::BTreeMap<String, String> = rep
            .scenarios
            .iter()
            .map(|s| (s.name.clone(), s.state_hash.clone()))
            .collect();
        let (_manifest, bytes) = vsdbox_dsl::pkg::pack_vsdpkg(&game, true, scenario_hashes)?;
        let out_path = entry.path.with_extension("vsdpkg");
        std::fs::write(&out_path, bytes)
            .map_err(|e| format!("Failed to write '{}': {}", out_path.display(), e))?;
        let _ = self.add_path(&out_path);
        Ok(out_path)
    }

    /// Create a brand-new verified starter `.vsd` mod inside `~/.vsdbox/mods/` and add it to the library.
    pub fn create_new_mod(&mut self, raw_name: &str) -> Result<usize, String> {
        let clean_title = raw_name.trim();
        let title = if clean_title.is_empty() {
            "My Custom Mod"
        } else {
            clean_title
        };
        let slug: String = title
            .to_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect::<String>()
            .trim_matches('_')
            .to_string();
        let slug = if slug.is_empty() {
            "custom_mod".to_string()
        } else {
            slug
        };

        std::fs::create_dir_all(&self.mods_dir)
            .map_err(|e| format!("Failed to create mods dir: {}", e))?;

        let mut path = self.mods_dir.join(format!("{}.vsd", slug));
        let mut suffix = 2u32;
        while path.exists() {
            path = self.mods_dir.join(format!("{}_{}.vsd", slug, suffix));
            suffix += 1;
        }

        let template = format!(
            r##"// {title} — Created from vsdbox Desktop Launcher
world {{
  title: "{title}"
  gravity: (0, -18.0, 0)
  tick_hz: 60
  bounds: [-60..60, -10..50, -60..60]
  sky: "sunset"
  seed: 42
  fuel_per_tick: 50000
}}

part arena_floor = box(26.0, 0.5, 26.0)
  | mat("#1e293b", roughness=0.45, pattern="grid", scale=0.8)

part goal_beacon = sphere(0.75, segs=18)
  | mat("#22d3ee", emissive=1.3, roughness=0.15)
  | add(torus(1.15, 0.12, segs=22, tube_segs=10) | mat("#ec4899", emissive=1.2))

part pillar = box(1.8, 4.0, 1.8)
  | mat("#334155", metallic=0.8, roughness=0.3, pattern="hex", scale=1.2)

prefab floor_p  {{ mesh: arena_floor, body: static, collider: box }}
prefab pillar_p {{ mesh: pillar,      body: static, collider: box }}
prefab goal_p   {{ mesh: goal_beacon, body: kinematic, collider: sphere, trigger: true, tags: ["goal"] }}

entity floor: floor_p  at (0, -0.25, 0)
entity p_l:   pillar_p at (-6.0, 2.0, -6.0)
entity p_r:   pillar_p at ( 6.0, 2.0, -6.0)
entity goal:  goal_p   at ( 0.0, 1.4, -8.0)

light center_glow {{ at: (0, 5.0, -6.0), color: "#38bdf8", intensity: 16.0, radius: 22.0 }}

player hero {{
  mode: tps
  spawn: (0, 1.1, 4.0)
  speed: 8.5
  jump: 7.5
}}

camera overview {{ at: (0, 6.5, 13.0), look: (0, 1.2, -6.0), fov: 58 }}

state {{
  @hud score: i32 = 0
  @hud status: str = "playing"
  elapsed: f32 = 0.0
}}

on_trigger(zone, other) {{
  if other == hero && has_tag(zone, "goal") && state.status == "playing" {{
    state.score = state.score + 100
    state.status = "won"
  }}
}}

on_tick(dt) {{
  state.elapsed = state.elapsed + dt
  set_rot(goal, (0.0, state.elapsed * 90.0, 20.0 * sin(state.elapsed * 2.0)))
}}

invariant valid_score {{ state.score >= 0 }}

scenario reach_goal {{
  seed: 42
  ticks: 180
  inputs: [ at 0..140 => {{ move: (0, 0, 1) }} ]
  expect: [ within 180 => state.status == "won" ]
}}
"##,
            title = title
        );

        std::fs::write(&path, template)
            .map_err(|e| format!("Failed to write mod file: {}", e))?;
        let (_, idx) = self.add_path(&path)?;
        let _ = self.verify_entry(idx);
        Ok(idx)
    }

    /// List candidate `.vsd` / `.vsdpkg` files in common workspace folders not yet added.
    pub fn discover_unadded_candidates(&self) -> Vec<PathBuf> {
        let existing: HashSet<PathBuf> = self.entries.iter().map(|e| e.path.clone()).collect();
        let mut out = Vec::new();
        let mut dirs = vec![PathBuf::from("."), self.mods_dir.clone()];
        dirs.extend(Self::example_dirs());
        for dir in dirs {
            for p in collect_game_files(&dir) {
                let canon = std::fs::canonicalize(&p).unwrap_or(p);
                if !existing.contains(&canon) && !out.contains(&canon) {
                    out.push(canon);
                }
            }
        }
        out.sort();
        out
    }
}

/// Game files directly inside `dir`, plus the entry point of each project sub-folder.
fn collect_game_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<PathBuf> = Vec::new();
    for p in read_dir.filter_map(|e| e.ok().map(|de| de.path())) {
        if p.is_file() && EntryKind::from_path(&p).is_some() {
            found.push(p);
        } else if p.is_dir() {
            let main = p.join("main.vsd");
            let named = p
                .file_name()
                .map(|n| p.join(format!("{}.vsd", n.to_string_lossy())));
            if main.is_file() {
                found.push(main);
            } else if let Some(named) = named.filter(|n| n.is_file()) {
                found.push(named);
            }
        }
    }
    found.sort();
    found
}

pub fn inspect_file_entry(path: &Path) -> Result<LibraryEntry, String> {
    let kind = EntryKind::from_path(path)
        .ok_or_else(|| format!("Unsupported file type (expected .vsd or .vsdpkg): {}", path.display()))?;
    let fallback_title = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Untitled")
        .to_string();

    match kind {
        EntryKind::Vsd => {
            match vsdbox_dsl::compile_file(path) {
                Ok(game) => Ok(LibraryEntry {
                    title: game.world.title,
                    path: path.to_path_buf(),
                    kind,
                    tick_hz: game.world.tick_hz,
                    sky: game.world.sky,
                    parts_count: game.parts.len(),
                    entities_count: game.entities.len(),
                    wasm_bytes: game.wasm.len(),
                    verdict: None,
                    last_verify_summary: None,
                    last_error: None,
                }),
                Err(diags) => {
                    let msg = diags
                        .first()
                        .map(|d| format!("[{}] L{:?}: {}", d.code, d.line, d.message))
                        .unwrap_or_else(|| "compile error".to_string());
                    Ok(LibraryEntry {
                        title: fallback_title,
                        path: path.to_path_buf(),
                        kind,
                        tick_hz: 60,
                        sky: "day".to_string(),
                        parts_count: 0,
                        entities_count: 0,
                        wasm_bytes: 0,
                        verdict: Some("FAIL".to_string()),
                        last_verify_summary: None,
                        last_error: Some(msg),
                    })
                }
            }
        }
        EntryKind::Vsdpkg => {
            let bytes = std::fs::read(path)
                .map_err(|e| format!("Failed to read '{}': {}", path.display(), e))?;
            let manifest = vsdbox_dsl::pkg::inspect_vsdpkg(&bytes)
                .map_err(|e| format!("Invalid .vsdpkg: {}", e))?;
            Ok(LibraryEntry {
                title: manifest.title,
                path: path.to_path_buf(),
                kind,
                tick_hz: manifest.tick_hz,
                sky: "packaged".to_string(),
                parts_count: manifest.parts_count,
                entities_count: manifest.entities_count,
                wasm_bytes: manifest.wasm_bytes,
                verdict: Some(manifest.verdict),
                last_verify_summary: Some(format!("Cartridge hash {}", manifest.package_hash)),
                last_error: None,
            })
        }
    }
}

/// Persistent local high score store saved at `~/.vsdbox/scores.json`.
#[derive(Debug, Clone)]
pub struct HighScoreStore {
    pub path: PathBuf,
    pub scores: std::collections::BTreeMap<String, i32>,
}

impl HighScoreStore {
    pub fn load_or_init() -> Self {
        Self::load_from_root(GameLibrary::default_root_dir())
    }

    pub fn load_from_root(root: PathBuf) -> Self {
        let path = root.join("scores.json");
        let scores = if let Ok(raw) = std::fs::read_to_string(&path) {
            serde_json::from_str::<std::collections::BTreeMap<String, i32>>(&raw)
                .unwrap_or_default()
        } else {
            std::collections::BTreeMap::new()
        };
        Self { path, scores }
    }

    fn key_for(game_path: &Path) -> String {
        game_path
            .canonicalize()
            .unwrap_or_else(|_| game_path.to_path_buf())
            .to_string_lossy()
            .to_string()
    }

    pub fn best_score(&self, game_path: &Path) -> Option<i32> {
        let key = Self::key_for(game_path);
        self.scores.get(&key).copied().or_else(|| {
            let raw = game_path.to_string_lossy();
            self.scores.get(raw.as_ref()).copied()
        })
    }

    /// Record a score if it beats the current stored best. Returns true if a new high score was saved.
    pub fn record_score(&mut self, game_path: &Path, score: i32) -> bool {
        if score <= 0 {
            return false;
        }
        let key = Self::key_for(game_path);
        let prev = self.scores.get(&key).copied().unwrap_or(0);
        if score > prev {
            self.scores.insert(key, score);
            let _ = self.save();
            true
        } else {
            false
        }
    }

    pub fn save(&self) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create scores dir: {}", e))?;
        }
        let json = serde_json::to_string_pretty(&self.scores)
            .map_err(|e| format!("failed to serialize scores: {}", e))?;
        std::fs::write(&self.path, json)
            .map_err(|e| format!("failed to write '{}': {}", self.path.display(), e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_create_verify_pack_persist_and_remove_roundtrip() {
        let tmp = std::env::temp_dir().join(format!(
            "vsdbox_lib_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);

        let mut lib = GameLibrary::load_from_root(tmp.clone(), false);
        assert!(lib.entries.is_empty());

        // Create a new starter mod -> auto-compiles & verifies PASS
        let idx = lib.create_new_mod("Neon Arena Test").expect("create_new_mod should succeed");
        assert_eq!(lib.entries.len(), 1);
        assert_eq!(lib.entries[idx].verdict.as_deref(), Some("PASS"));

        // Pack into .vsdpkg cartridge -> adds cartridge entry to library
        let pkg_path = lib.pack_entry(idx).expect("pack_entry should succeed");
        assert!(pkg_path.exists());
        assert_eq!(lib.entries.len(), 2);
        assert_eq!(lib.entries[1].kind, EntryKind::Vsdpkg);

        // Reload from disk and verify persistence
        let mut reloaded = GameLibrary::load_from_root(tmp.clone(), false);
        assert_eq!(reloaded.entries.len(), 2);
        assert_eq!(reloaded.entries[0].title, "Neon Arena Test");

        // Remove entry
        reloaded.remove_entry(1).expect("should remove");
        assert_eq!(reloaded.entries.len(), 1);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn high_score_store_records_best_and_persists() {
        let tmp = std::env::temp_dir().join(format!(
            "vsdbox_scores_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        let game_path = tmp.join("arena.vsd");

        let mut store = HighScoreStore::load_from_root(tmp.clone());
        assert_eq!(store.best_score(&game_path), None);
        assert!(!store.record_score(&game_path, 0));
        assert!(store.record_score(&game_path, 150));
        assert!(!store.record_score(&game_path, 120));
        assert!(store.record_score(&game_path, 420));
        assert_eq!(store.best_score(&game_path), Some(420));

        let reloaded = HighScoreStore::load_from_root(tmp.clone());
        assert_eq!(reloaded.best_score(&game_path), Some(420));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
