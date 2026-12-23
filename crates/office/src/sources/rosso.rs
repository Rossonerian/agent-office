//! ROSSO watcher: tails every recent job's `logbook.jsonl` (deliveries) and `mailroom.jsonl`
//! (escalations, refusals) under `~/.claude/run/rosso/` and emits `EventKind::RossoMail`.
use office_core::model::{Alert, AlertLevel, AutoJob, ReportKind, WaveCall, WaveState};
use office_core::{config::Config, paths, Event, EventKind, SourceKind};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const POLL_EVERY: Duration = Duration::from_secs(2);
const TRAY_EVERY: Duration = Duration::from_secs(5);
const MAX_JOB_AGE: Duration = Duration::from_secs(2 * 3600);
const MAX_BODY_CHARS: usize = 16_000;
const MAX_LINE_CHUNK: usize = 4 << 20;

/// `$OFFICE_ROSSO_DIR`, else `~/.claude/run/rosso`.
pub fn rosso_dir() -> PathBuf {
    match std::env::var_os("OFFICE_ROSSO_DIR") {
        Some(d) if !d.is_empty() => PathBuf::from(d),
        _ => paths::claude_dir().join("run").join("rosso"),
    }
}

pub fn spawn(_cfg: &Config, tx: Sender<Event>) -> anyhow::Result<()> {
    let dir = rosso_dir();
    std::thread::Builder::new().name("rosso".into()).spawn(move || {
        let mut tails = Tails::default();
        let mut initial = true;
        let mut last_trays: Option<std::time::Instant> = None;
        let mut last_waves: BTreeMap<String, WaveState> = BTreeMap::new();
        let mut last_auto_jobs: Vec<AutoJob> = Vec::new();
        let mut seen_auto_docs: HashMap<PathBuf, (u64, u64)> = HashMap::new();
        let mut wave_cache = WaveCache::default();
        let mut auto_cache: HashMap<PathBuf, (FileSig, AutoJob)> = HashMap::new();
        let mut auto_initial = true;
        loop {
            let mut evs = poll(&dir, &mut tails, initial);
            if last_trays.is_none_or(|t| t.elapsed() >= TRAY_EVERY) {
                last_trays = Some(std::time::Instant::now());
                evs.extend(scan_in_trays(&dir).into_iter().map(|(slug, count)| EventKind::InTray { slug, count }));
                let waves = scan_waves_cached(&dir, paths::now_ms(), &mut wave_cache);
                if waves != last_waves {
                    last_waves = waves.clone();
                    evs.push(EventKind::Waves(waves));
                }
                let auto_jobs = scan_auto_jobs_cached(&dir, &mut auto_cache);
                evs.extend(auto_doc_events(&dir, &auto_jobs, &mut seen_auto_docs, auto_initial));
                auto_initial = false;
                if auto_jobs != last_auto_jobs {
                    last_auto_jobs = auto_jobs.clone();
                    evs.push(EventKind::AutoJobs(auto_jobs));
                }
            }
            for k in evs {
                if tx.send(Event::now(SourceKind::Rosso, k)).is_err() {
                    return;
                }
            }
            initial = false;
            std::thread::sleep(POLL_EVERY);
        }
    })?;
    Ok(())
}

#[derive(Default)]
pub struct Tails {
    offsets: HashMap<PathBuf, u64>,
    skip_until_nl: HashSet<PathBuf>,
    missed_polls: HashMap<PathBuf, u8>,
    pruned: HashSet<PathBuf>,
}

#[derive(Clone, Copy, PartialEq)]
enum FileKind {
    Logbook,
    Mailroom,
}

/// One scan of the rosso dir: new lines since the last scan, as events. Files first seen during
/// the `initial` scan start at their end (no history replay); files that appear later start at 0.
pub fn poll(dir: &Path, tails: &mut Tails, initial: bool) -> Vec<EventKind> {
    let mut out = Vec::new();
    let mut seen_paths: HashSet<PathBuf> = HashSet::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let jd = e.path();
            if !jd.is_dir() {
                continue;
            }
            let fresh = std::fs::metadata(jd.join("job.json"))
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| SystemTime::now().duration_since(t).ok())
                .map(|age| age <= MAX_JOB_AGE)
                .unwrap_or(false);
            if !fresh {
                continue;
            }
            let job = e.file_name().to_string_lossy().into_owned();
            if !valid_job_name(&job) {
                continue;
            }
            for (name, fk) in [("logbook.jsonl", FileKind::Logbook), ("mailroom.jsonl", FileKind::Mailroom)] {
                let path = jd.join(name);
                seen_paths.insert(path.clone());
                tails.missed_polls.remove(&path);
                for line in new_lines(&path, tails, initial, &mut out) {
                    let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
                    if let Some(k) = line_event(dir, &job, fk, &v) {
                        out.push(k);
                    }
                }
            }
        }
    }
    let tracked: Vec<PathBuf> = tails.offsets.keys().cloned().collect();
    for p in tracked {
        if seen_paths.contains(&p) {
            tails.missed_polls.remove(&p);
            continue;
        }
        let dir_gone = !p.parent().is_some_and(|d| d.exists());
        let missed = tails.missed_polls.entry(p.clone()).and_modify(|c| *c = c.saturating_add(1)).or_insert(1);
        if dir_gone || *missed >= 5 {
            tails.offsets.remove(&p);
            tails.skip_until_nl.remove(&p);
            tails.missed_polls.remove(&p);
            if !dir_gone {
                tails.pruned.insert(p);
            }
        }
    }
    if tails.pruned.len() > 512 {
        tails.pruned.retain(|p| p.exists());
    }
    tails.skip_until_nl.retain(|p| tails.offsets.contains_key(p));
    tails.missed_polls.retain(|p, _| tails.offsets.contains_key(p));
    out
}

/// In-tray counts: files in `<job>/desks/<slug>/received/` of every job updated within the last
/// two hours. When several jobs have a desk with the same slug, the freshest job wins. Slugs that
/// had a tray but are empty now report 0, so a badge clears.
pub fn scan_in_trays(dir: &Path) -> Vec<(String, u32)> {
    let mut best: HashMap<String, (SystemTime, u32)> = HashMap::new();
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    for e in rd.flatten() {
        let jd = e.path();
        let Some(mtime) = std::fs::metadata(jd.join("job.json")).and_then(|m| m.modified()).ok() else { continue };
        if SystemTime::now().duration_since(mtime).map(|a| a > MAX_JOB_AGE).unwrap_or(false) {
            continue;
        }
        let Ok(desks) = std::fs::read_dir(jd.join("desks")) else { continue };
        for d in desks.flatten().take(64) {
            let slug = d.file_name().to_string_lossy().into_owned();
            // read_dir follows nothing: symlink entries inside received/ are counted as entries
            let n = std::fs::read_dir(d.path().join("received")).map(|r| r.flatten().count().min(99) as u32).unwrap_or(0);
            if best.get(&slug).is_none_or(|(t, _)| mtime > *t) {
                best.insert(slug, (mtime, n));
            }
        }
    }
    let mut v: Vec<(String, u32)> = best.into_iter().map(|(k, (_, n))| (k, n)).collect();
    v.sort();
    v
}

const RELAY_TTL_MS: u64 = 900_000;

fn is_leap_year(y: u32) -> bool {
    (y.is_multiple_of(4) && !y.is_multiple_of(100)) || y.is_multiple_of(400)
}

fn days_in_month(y: u32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(y) => 29,
        2 => 28,
        _ => 0,
    }
}

/// Days since 1970-01-01 using Howard Hinnant's civil-from-days / days-from-civil integer math.
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m_adj = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * m_adj as i64 + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Parse an ISO-8601 UTC timestamp (`"YYYY-MM-DDTHH:MM:SS(.fff)Z"`) into epoch milliseconds.
pub fn parse_iso_ms(s: &str) -> Option<u64> {
    let b = s.as_bytes();
    if b.len() < 20
        || b[4] != b'-'
        || b[7] != b'-'
        || (b[10] != b'T' && b[10] != b't')
        || b[13] != b':'
        || b[16] != b':'
        || (*b.last()? != b'Z' && *b.last()? != b'z')
    {
        return None;
    }
    let parse_u = |slice: &str| -> Option<u32> {
        if !slice.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        slice.parse().ok()
    };
    let year = parse_u(&s[0..4])?;
    let month = parse_u(&s[5..7])?;
    let day = parse_u(&s[8..10])?;
    let hour = parse_u(&s[11..13])?;
    let min = parse_u(&s[14..16])?;
    let sec = parse_u(&s[17..19])?;
    if !(1..=12).contains(&month) || day == 0 || day > days_in_month(year, month) || hour > 23 || min > 59 || sec > 59 {
        return None;
    }
    let tail = &s[19..s.len() - 1];
    let ms: u64 = if tail.is_empty() {
        0
    } else {
        let frac = tail.strip_prefix('.')?;
        if frac.is_empty() || !frac.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let mut mul = 100u64;
        let mut acc = 0u64;
        for ch in frac.bytes().take(3) {
            acc += (ch - b'0') as u64 * mul;
            mul /= 10;
        }
        acc
    };
    let days = days_from_civil(year as i64, month, day);
    if days < 0 {
        return None;
    }
    Some((days as u64) * 86_400_000 + (hour as u64 * 3600 + min as u64 * 60 + sec as u64) * 1000 + ms)
}

fn is_fresh_time(t: SystemTime) -> bool {
    SystemTime::now().duration_since(t).map(|age| age <= MAX_JOB_AGE).unwrap_or(false)
}

fn mtime_ms(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn read_json_bounded(path: &Path) -> Option<Value> {
    let f = std::fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    f.take(1 << 20).read_to_end(&mut buf).ok()?;
    serde_json::from_slice(&buf).ok()
}

fn clean_verdict(v: Option<&str>) -> Option<String> {
    let v = v?.trim();
    if v.is_empty() || v == "-" || v.eq_ignore_ascii_case("none") {
        None
    } else {
        Some(v.to_string())
    }
}

type FileSig = (u64, u64);

fn file_sig(path: &Path) -> Option<FileSig> {
    let meta = std::fs::metadata(path).ok()?;
    let m = meta.modified().ok()?;
    Some((mtime_ms(m), meta.len()))
}

#[derive(Default)]
struct WaveCacheEntry {
    state_sigs: Vec<(PathBuf, FileSig)>,
    job_sig: Option<FileSig>,
    sibling_sig: Option<FileSig>,
    has_relays: bool,
    wave: WaveState,
}

#[derive(Default)]
struct WaveCache {
    jobs: HashMap<PathBuf, WaveCacheEntry>,
}

/// Scan active ROSSO job directories under `dir` and return the freshest wave snapshot per job.
pub fn scan_waves(dir: &Path, now_ms: u64) -> BTreeMap<String, WaveState> {
    scan_waves_cached(dir, now_ms, &mut WaveCache::default())
}

fn scan_waves_cached(dir: &Path, now_ms: u64, cache: &mut WaveCache) -> BTreeMap<String, WaveState> {
    let mut out = BTreeMap::new();
    let mut seen_jobs: HashSet<PathBuf> = HashSet::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        cache.jobs.clear();
        return out;
    };
    for e in rd.flatten().take(256) {
        let jd = e.path();
        if !jd.is_dir() {
            continue;
        }
        let job_json_path = jd.join("job.json");
        let job_meta = std::fs::metadata(&job_json_path).ok();
        let job_mtime = job_meta.as_ref().and_then(|m| m.modified().ok());
        let job_fresh = job_mtime.is_some_and(is_fresh_time);
        let job_sig = job_meta.and_then(|m| job_mtime.map(|mt| (mtime_ms(mt), m.len())));
        let runs_dir = jd.join("runs");
        let Ok(runs_rd) = std::fs::read_dir(&runs_dir) else { continue };

        let mut any_state_fresh = false;
        let mut state_files: Vec<(PathBuf, String, SystemTime, u64)> = Vec::new();
        for re in runs_rd.flatten().take(256) {
            let fname = re.file_name().to_string_lossy().into_owned();
            let Some(plan) = fname.strip_suffix(".state.json").filter(|p| !p.is_empty()) else {
                continue;
            };
            let Ok(meta) = std::fs::metadata(re.path()) else { continue };
            let Ok(mtime) = meta.modified() else { continue };
            if is_fresh_time(mtime) {
                any_state_fresh = true;
            }
            state_files.push((re.path(), plan.to_string(), mtime, meta.len()));
        }

        if !(job_fresh || any_state_fresh) {
            continue;
        }
        seen_jobs.insert(jd.clone());
        let job = e.file_name().to_string_lossy().into_owned();
        let mut state_sigs: Vec<(PathBuf, FileSig)> = state_files
            .iter()
            .map(|(p, _, mt, len)| (p.clone(), (mtime_ms(*mt), *len)))
            .collect();
        state_sigs.sort_by(|a, b| a.0.cmp(&b.0));

        if let Some(cached) = cache.jobs.get(&jd) {
            let sibling_sig = file_sig(&runs_dir.join(format!("{}.json", cached.wave.plan)));
            if !cached.has_relays
                && cached.job_sig == job_sig
                && cached.sibling_sig == sibling_sig
                && cached.state_sigs == state_sigs
            {
                out.insert(job, cached.wave.clone());
                continue;
            }
        }

        let mut best: Option<(u64, u64, String, Value)> = None;
        for (path, plan, mtime, _) in state_files {
            let Some(state_val) = read_json_bounded(&path) else { continue };
            let fm_ms = mtime_ms(mtime);
            let updated_ms = state_val
                .get("updated")
                .and_then(|u| u.as_u64().or_else(|| u.as_str().and_then(parse_iso_ms)))
                .unwrap_or(fm_ms);
            let replace = best.as_ref().is_none_or(|(bu, bf, _, _)| (updated_ms, fm_ms) > (*bu, *bf));
            if replace {
                best = Some((updated_ms, fm_ms, plan, state_val));
            }
        }

        let Some((updated_ms, _, plan, state_val)) = best else { continue };
        let has_relays = state_val
            .get("relay")
            .and_then(Value::as_object)
            .is_some_and(|r| !r.is_empty());
        let sibling_sig = file_sig(&runs_dir.join(format!("{plan}.json")));

        let mut calls = Vec::new();
        let done_obj = state_val.get("done").and_then(Value::as_object);
        let done = done_obj.map(|m| m.len() as u32).unwrap_or(0);
        if let Some(m) = done_obj {
            for (title, entry) in m {
                calls.push(WaveCall {
                    title: title.clone(),
                    status: s(entry, "status").unwrap_or("OK").to_string(),
                    verdict: clean_verdict(s(entry, "verdict")),
                    relay: false,
                });
            }
        }

        let mut relay_inflight = 0u32;
        if let Some(relay_obj) = state_val.get("relay").and_then(Value::as_object) {
            for (title, entry) in relay_obj {
                if done_obj.is_some_and(|d| d.contains_key(title)) {
                    continue;
                }
                let Some(issued_ms) = s(entry, "issued").and_then(parse_iso_ms) else { continue };
                if now_ms.saturating_sub(issued_ms) < RELAY_TTL_MS {
                    calls.push(WaveCall {
                        title: title.clone(),
                        status: "RELAY".into(),
                        verdict: None,
                        relay: true,
                    });
                    relay_inflight += 1;
                }
            }
        }

        let accounted = done.saturating_add(relay_inflight);
        let sibling_total = read_json_bounded(&runs_dir.join(format!("{plan}.json")))
            .and_then(|v| v.get("calls").and_then(Value::as_array).map(|a| a.len() as u32));
        let pending = if let Some(total) = sibling_total {
            total.saturating_sub(accounted)
        } else if plan == "council-r2" {
            let seats = read_json_bounded(&job_json_path)
                .and_then(|v| {
                    v.get("participants").and_then(Value::as_array).map(|arr| {
                        arr.iter().filter(|x| x.as_str().is_some_and(|p| p.ends_with(" Seat"))).count() as u32
                    })
                })
                .unwrap_or(0);
            seats.saturating_sub(accounted)
        } else if plan == "inspect" {
            2u32.saturating_sub(accounted)
        } else {
            0
        };

        calls.sort_by(|a, b| b.relay.cmp(&a.relay).then_with(|| a.title.cmp(&b.title)));
        calls.truncate(16);

        let wave = WaveState {
            job: job.clone(),
            plan,
            updated_ms,
            done,
            relay_inflight,
            pending,
            calls,
        };
        cache.jobs.insert(
            jd,
            WaveCacheEntry {
                state_sigs,
                job_sig,
                sibling_sig,
                has_relays,
                wave: wave.clone(),
            },
        );
        out.insert(job, wave);
    }
    cache.jobs.retain(|jd, _| seen_jobs.contains(jd));
    out
}

fn u32_field(v: &Value, k: &str) -> u32 {
    v.get(k).and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok()).unwrap_or(0)
}

fn read_doc_bounded(path: &Path) -> Option<String> {
    let f = std::fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    f.take(128 * 1024).read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).chars().take(MAX_BODY_CHARS).collect())
}

/// Scan `<rosso_dir>/<job>/auto.json` for `rosso-auto` autonomous pipeline snapshots.
pub fn scan_auto_jobs(rosso_dir: &Path) -> Vec<AutoJob> {
    scan_auto_jobs_cached(rosso_dir, &mut HashMap::new())
}

fn scan_auto_jobs_cached(rosso_dir: &Path, cache: &mut HashMap<PathBuf, (FileSig, AutoJob)>) -> Vec<AutoJob> {
    let mut out = Vec::new();
    let mut seen_jobs: HashSet<PathBuf> = HashSet::new();
    let Ok(rd) = std::fs::read_dir(rosso_dir) else {
        cache.clear();
        return out;
    };
    for e in rd.flatten().take(256) {
        let jd = e.path();
        if !jd.is_dir() {
            continue;
        }
        let auto_path = jd.join("auto.json");
        let Some(sig) = file_sig(&auto_path) else { continue };
        seen_jobs.insert(jd.clone());
        if let Some((cached_sig, cached_job)) = cache.get(&jd) {
            if *cached_sig == sig {
                out.push(cached_job.clone());
                continue;
            }
        }
        let Some(v) = read_json_bounded(&auto_path) else { continue };
        let dir_name = e.file_name().to_string_lossy().into_owned();
        let job = s(&v, "job").unwrap_or(&dir_name).to_string();
        if !valid_job_name(&job) {
            continue;
        }
        let started_at = v
            .get("startedAt")
            .and_then(|x| x.as_u64().or_else(|| x.as_str().and_then(parse_iso_ms)))
            .unwrap_or(0);
        let auto_job = AutoJob {
            job,
            task: s(&v, "task").unwrap_or("").to_string(),
            flow: s(&v, "flow").unwrap_or("").to_string(),
            phase: s(&v, "phase").unwrap_or("").to_string(),
            status: s(&v, "status").unwrap_or("").to_string(),
            calls_used: u32_field(&v, "callsUsed"),
            max_calls: u32_field(&v, "maxCalls"),
            started_at,
            elapsed_base_ms: v.get("elapsedBaseMs").and_then(Value::as_u64).unwrap_or(0),
            max_minutes: u32_field(&v, "maxMinutes"),
            driver_pid: v.get("driverPid").and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok()),
            abort_requested: v.get("abortRequested").and_then(Value::as_bool).unwrap_or(false),
            active_calls: v.get("activeCalls").and_then(Value::as_object).map(|m| m.len()).unwrap_or(0),
            ruling: v.get("arbitration").and_then(|a| s(a, "ruling")).map(str::to_string),
            branch: s(&v, "branch").map(str::to_string),
            worktree_path: s(&v, "worktreePath").map(str::to_string),
            report_path: s(&v, "reportPath").map(str::to_string),
            needs_path: s(&v, "needsPath").map(str::to_string),
            last_error: s(&v, "lastError").map(str::to_string),
        };
        cache.insert(jd, (sig, auto_job.clone()));
        out.push(auto_job);
    }
    cache.retain(|jd, _| seen_jobs.contains(jd));
    out.sort_by(|a, b| {
        (b.status == "running")
            .cmp(&(a.status == "running"))
            .then_with(|| b.started_at.cmp(&a.started_at))
            .then_with(|| a.job.cmp(&b.job))
    });
    out
}

fn valid_job_name(job: &str) -> bool {
    !job.is_empty() && !job.contains('/') && !job.contains('\\') && !job.contains("..")
}

/// Safely read a ROSSO document: must be a regular non-symlink file whose canonical path
/// resides inside `canonicalize(rosso_dir)`.
pub fn read_rosso_doc(rosso_dir: &Path, p: &Path) -> Option<String> {
    let meta = std::fs::symlink_metadata(p).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return None;
    }
    let canon_dir = std::fs::canonicalize(rosso_dir).ok()?;
    let canon_p = std::fs::canonicalize(p).ok()?;
    if !canon_p.starts_with(&canon_dir) {
        return None;
    }
    read_doc_bounded(&canon_p)
}

/// Scan `REPORT.md` / `NEEDS_USER_INPUT.md` for `AutoJob`s, emitting Boss Inbox `Report` handoffs
/// and non-initial `Alert`s while deduplicating unchanged files across polls.
pub fn auto_doc_events(
    rosso_dir: &Path,
    jobs: &[AutoJob],
    seen: &mut HashMap<PathBuf, (u64, u64)>,
    initial: bool,
) -> Vec<EventKind> {
    let mut out = Vec::new();
    let mut queue_tickets = std::collections::BTreeMap::new();
    let mut q_pos = 1u32;
    for j in jobs {
        if !valid_job_name(&j.job) {
            continue;
        }
        if j.status == "queued" {
            queue_tickets.insert(
                format!("rosso-auto:{}", j.job),
                office_core::QueueTicket {
                    pos: q_pos,
                    since_ms: j.started_at,
                    repo_busy: false,
                },
            );
            q_pos += 1;
        }
        let report_path = j
            .report_path
            .as_deref()
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| rosso_dir.join(&j.job).join("REPORT.md"));
        let needs_path = j
            .needs_path
            .as_deref()
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| rosso_dir.join(&j.job).join("NEEDS_USER_INPUT.md"));

        for (path, is_needs) in [(report_path, false), (needs_path, true)] {
            let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
            if meta.file_type().is_symlink() || !meta.is_file() {
                continue;
            }
            let modified = meta.modified().ok();
            let sig = (modified.map(mtime_ms).unwrap_or(0), meta.len());
            if seen.get(&path) == Some(&sig) {
                continue;
            }

            if initial && !modified.is_some_and(is_fresh_time) {
                seen.insert(path.clone(), sig);
                continue;
            }
            let Some(body) = read_rosso_doc(rosso_dir, &path) else { continue };
            seen.insert(path.clone(), sig);
            let title = if is_needs {
                format!("rosso-auto {}: NEEDS_USER_INPUT", j.job)
            } else if let Some(ruling) = j.ruling.as_deref().filter(|s| !s.is_empty()) {
                format!("rosso-auto {}: REPORT ({ruling})", j.job)
            } else if !j.status.is_empty() {
                format!("rosso-auto {}: REPORT ({})", j.job, j.status)
            } else {
                format!("rosso-auto {}: REPORT", j.job)
            };
            out.push(EventKind::Handoff {
                from: format!("rosso-auto:{}", j.job),
                to: None,
                kind: ReportKind::Report,
                title,
                body,
                brief: j.task.clone(),
            });
            if !initial {
                let (level, code, message) = if is_needs {
                    let phase = if j.phase.is_empty() { "stopped" } else { &j.phase };
                    (
                        AlertLevel::Warn,
                        "rosso_needs_input",
                        format!("rosso-auto {}: needs user input ({phase})", j.job),
                    )
                } else {
                    let level = if j.status == "done" { AlertLevel::Info } else { AlertLevel::Warn };
                    let status = if j.status.is_empty() { "done" } else { &j.status };
                    (
                        level,
                        "rosso_report",
                        format!("rosso-auto {}: report ready ({status})", j.job),
                    )
                };
                out.push(EventKind::Alert(Alert {
                    at_ms: paths::now_ms(),
                    level,
                    agent: None,
                    code: code.into(),
                    message,
                }));
            }
        }
    }
    if !queue_tickets.is_empty() {
        out.push(EventKind::QueueTickets(queue_tickets));
    }
    if seen.len() > 512 {
        let keep: std::collections::HashSet<&str> = jobs.iter().map(|j| j.job.as_str()).collect();
        seen.retain(|p, _| p.parent().and_then(|d| d.file_name()).and_then(|n| n.to_str()).is_some_and(|n| keep.contains(n)));
    }
    out
}

fn new_lines(path: &Path, tails: &mut Tails, initial: bool, alerts: &mut Vec<EventKind>) -> Vec<String> {
    let Ok(mut f) = std::fs::File::open(path) else { return Vec::new() };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let start = match tails.offsets.get(path) {
        None if initial || tails.pruned.remove(path) => {
            tails.offsets.insert(path.to_path_buf(), len);
            return Vec::new();
        }
        None => 0,
        Some(&o) if o > len => {
            tails.skip_until_nl.remove(path);
            0
        }
        Some(&o) => o,
    };
    if start >= len || f.seek(SeekFrom::Start(start)).is_err() {
        return Vec::new();
    }
    let mut buf = Vec::new();
    let _ = f.take(MAX_LINE_CHUNK as u64).read_to_end(&mut buf);
    if buf.is_empty() {
        return Vec::new();
    }
    if tails.skip_until_nl.contains(path) {
        let Some(first_nl) = buf.iter().position(|b| *b == b'\n') else {
            tails.offsets.insert(path.to_path_buf(), start + buf.len() as u64);
            return Vec::new();
        };
        tails.skip_until_nl.remove(path);
        let rest = &buf[first_nl + 1..];
        let used_rest = rest.iter().rposition(|b| *b == b'\n').map(|i| i + 1).unwrap_or(0);
        tails.offsets.insert(path.to_path_buf(), start + (first_nl + 1 + used_rest) as u64);
        return String::from_utf8_lossy(&rest[..used_rest])
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(str::to_string)
            .collect();
    }
    // only complete lines; leave a partial tail for the next scan
    let used = buf.iter().rposition(|b| *b == b'\n').map(|i| i + 1).unwrap_or(0);
    if used == 0 && buf.len() >= MAX_LINE_CHUNK {
        tails.skip_until_nl.insert(path.to_path_buf());
        tails.offsets.insert(path.to_path_buf(), start + buf.len() as u64);
        alerts.push(EventKind::Alert(Alert {
            at_ms: paths::now_ms(),
            level: AlertLevel::Warn,
            agent: None,
            code: "rosso_oversized_line".into(),
            message: format!(
                "rosso skipped oversized line (>= 4 MiB) in {}",
                path.file_name().and_then(|n| n.to_str()).unwrap_or("jsonl")
            ),
        }));
        return Vec::new();
    }
    tails.offsets.insert(path.to_path_buf(), start + used as u64);
    String::from_utf8_lossy(&buf[..used]).lines().filter(|l| !l.trim().is_empty()).map(str::to_string).collect()
}

fn s<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str).filter(|x| !x.is_empty())
}

fn titles(v: &Value) -> Vec<String> {
    match v.get("to") {
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::to_string).collect(),
        Some(Value::String(t)) if !t.is_empty() => vec![t.clone()],
        _ => Vec::new(),
    }
}

fn line_event(rosso_dir: &Path, job: &str, fk: FileKind, v: &Value) -> Option<EventKind> {
    match fk {
        FileKind::Logbook => {
            let mut doc_path = s(v, "doc").map(str::to_string);
            let body = doc_path
                .as_deref()
                .and_then(|p| read_rosso_doc(rosso_dir, Path::new(p)))
                .unwrap_or_else(|| {
                    doc_path = None;
                    String::new()
                });
            Some(EventKind::RossoMail {
                job: job.to_string(),
                from_title: s(v, "from")?.to_string(),
                to_titles: titles(v),
                doc_type: s(v, "type").unwrap_or("Document").to_string(),
                verdict: s(v, "verdict").map(str::to_string),
                subject: s(v, "subject").or_else(|| s(v, "ref")).unwrap_or("").to_string(),
                doc_path,
                escalation: false,
                body,
            })
        }
        FileKind::Mailroom => match s(v, "event")? {
            "escalation" => Some(EventKind::RossoMail {
                job: job.to_string(),
                from_title: s(v, "from")?.to_string(),
                to_titles: titles(v),
                doc_type: "Escalation".into(),
                verdict: None,
                subject: s(v, "ref").unwrap_or("").to_string(),
                doc_path: None,
                escalation: true,
                body: String::new(),
            }),
            "refused" => Some(EventKind::Alert(Alert {
                at_ms: paths::now_ms(),
                level: AlertLevel::Warn,
                agent: None,
                code: "rosso_refused".into(),
                message: format!(
                    "rosso refused {} from {}: {}",
                    s(v, "type").unwrap_or("?"),
                    s(v, "from").unwrap_or("?"),
                    s(v, "reason").unwrap_or("?")
                ),
            })),
            _ => None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// Fresh, empty per-test temp dir.
    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("office-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn tails_new_lines_only() {
        let d = std::env::temp_dir().join(format!("office-rosso-{}", std::process::id()));
        let job = d.join("j1");
        std::fs::create_dir_all(&job).unwrap();
        std::fs::write(job.join("job.json"), "{}").unwrap();
        let doc = job.join("d.md");
        std::fs::write(&doc, "hello body").unwrap();
        let lb = job.join("logbook.jsonl");
        std::fs::write(&lb, "{\"from\":\"Old\",\"to\":[\"CEO\"],\"type\":\"Memo\"}\n").unwrap();
        let mut t = Tails::default();
        assert!(poll(&d, &mut t, true).is_empty());
        let mut f = std::fs::OpenOptions::new().append(true).open(&lb).unwrap();
        let entry = serde_json::json!({
            "from": "Test Inspector",
            "to": ["Chief of Staff"],
            "type": "Inspection Report",
            "verdict": "PASS",
            "subject": "S",
            "doc": doc.to_string_lossy(),
        });
        writeln!(f, "{entry}").unwrap();
        write!(f, "{{\"from\":\"partial").unwrap();
        let mut mr = std::fs::File::create(job.join("mailroom.jsonl")).unwrap();
        writeln!(mr, "{{\"event\":\"escalation\",\"ref\":\"R-1\",\"from\":\"Security Seat\",\"to\":[\"CEO\"]}}").unwrap();
        writeln!(mr, "{{\"event\":\"refused\",\"from\":\"X\",\"type\":\"Critique\",\"reason\":\"no\"}}").unwrap();
        let evs = poll(&d, &mut t, false);
        assert_eq!(evs.len(), 3, "{evs:?}");
        let mut seen = 0;
        for k in &evs {
            match k {
                EventKind::RossoMail { from_title, escalation: false, body, verdict, to_titles, .. } => {
                    assert_eq!(from_title, "Test Inspector");
                    assert_eq!(body, "hello body");
                    assert_eq!(verdict.as_deref(), Some("PASS"));
                    assert_eq!(to_titles, &vec!["Chief of Staff".to_string()]);
                    seen += 1;
                }
                EventKind::RossoMail { escalation: true, doc_type, subject, .. } => {
                    assert_eq!((doc_type.as_str(), subject.as_str()), ("Escalation", "R-1"));
                    seen += 1;
                }
                EventKind::Alert(a) => {
                    assert!(a.message.contains("refused Critique from X"));
                    seen += 1;
                }
                _ => {}
            }
        }
        assert_eq!(seen, 3);
        assert!(poll(&d, &mut t, false).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn counts_in_tray_per_desk_freshest_job_wins() {
        let d = std::env::temp_dir().join(format!("office-trays-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let j = d.join("job-a");
        for (slug, n) in [("chief-inspector", 3), ("technician", 0)] {
            let r = j.join("desks").join(slug).join("received");
            std::fs::create_dir_all(&r).unwrap();
            for i in 0..n {
                std::fs::write(r.join(format!("doc{i}.md")), "x").unwrap();
            }
        }
        std::fs::create_dir_all(j.join("desks/chief-of-staff/authored")).unwrap();
        std::fs::write(j.join("job.json"), "{}").unwrap();
        // a stale job is ignored
        let old = d.join("old");
        std::fs::create_dir_all(old.join("desks/ghost/received")).unwrap();
        std::fs::write(old.join("desks/ghost/received/x"), "x").unwrap();
        std::fs::write(old.join("job.json"), "{}").unwrap();
        let f = std::fs::File::options().write(true).open(old.join("job.json")).unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(3 * 3600)).unwrap();
        let v = scan_in_trays(&d);
        assert_eq!(v, vec![("chief-inspector".to_string(), 3), ("chief-of-staff".to_string(), 0), ("technician".to_string(), 0)]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn parses_iso_utc_timestamps() {
        assert_eq!(parse_iso_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_iso_ms("1970-01-01T00:00:01.25Z"), Some(1250));
        assert_eq!(parse_iso_ms("1970-01-02T03:04:05.006Z"), Some(86_400_000 + (3 * 3600 + 4 * 60 + 5) * 1000 + 6));
        // 2020-02-29 leap day is valid; 2021-02-29 is invalid
        assert_eq!(parse_iso_ms("2020-02-29T12:00:00Z"), Some(18_321 * 86_400_000 + 12 * 3600 * 1000));
        assert_eq!(parse_iso_ms("2021-02-29T12:00:00Z"), None);
        assert_eq!(parse_iso_ms("2026-13-01T00:00:00Z"), None);
        assert_eq!(parse_iso_ms("2026-01-01T00:00:00"), None);
        assert_eq!(parse_iso_ms("2026-01-01T00:00:00.Z"), None);
        assert_eq!(parse_iso_ms("1969-12-31T23:59:59Z"), None);
    }

    #[test]
    fn scans_waves_verdicts_relays_pending_and_freshest_plan() {
        let d = std::env::temp_dir().join(format!("office-waves-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);

        // Job 1: freshest .state.json wins, verdicts stripped, active vs expired relay, sibling <plan>.json pending
        let j1 = d.join("job-sibling");
        std::fs::create_dir_all(j1.join("runs")).unwrap();
        std::fs::write(j1.join("job.json"), "{}").unwrap();
        std::fs::write(
            j1.join("runs/old-plan.state.json"),
            r#"{"updated":"2026-11-25T15:00:00Z","done":{"Old":{"status":"OK"}}}"#,
        )
        .unwrap();
        std::fs::write(
            j1.join("runs/smoke-plan.json"),
            r#"{"calls":[{},{},{},{},{}]}"#,
        )
        .unwrap();
        std::fs::write(
            j1.join("runs/smoke-plan.state.json"),
            r#"{
                "updated":"2026-11-25T15:10:00Z",
                "done":{
                    "Technician":{"status":"OK","verdict":"PASS"},
                    "Reviewer":{"status":"OK","verdict":"-"},
                    "Auditor":{"status":"OK","verdict":"none"},
                    "DoneAlready":{"status":"OK","verdict":""}
                },
                "relay":{
                    "ActiveRelay":{"issued":"2026-11-25T15:05:00Z"},
                    "ExpiredRelay":{"issued":"2026-11-25T14:50:00Z"},
                    "DoneAlready":{"issued":"2026-11-25T15:08:00Z"}
                }
            }"#,
        )
        .unwrap();

        // Job 2: council-r2 uses job.json participants ending with " Seat"
        let j2 = d.join("job-council");
        std::fs::create_dir_all(j2.join("runs")).unwrap();
        std::fs::write(
            j2.join("job.json"),
            r#"{"participants":["Chief of Staff","Security Seat","Reliability Seat","Product Seat"]}"#,
        )
        .unwrap();
        std::fs::write(
            j2.join("runs/council-r2.state.json"),
            r#"{"updated":"2026-11-25T15:09:00Z","done":{"Security Seat":{"status":"OK","verdict":"APPROVE"}}}"#,
        )
        .unwrap();

        // Job 3: stale job is ignored
        let j3 = d.join("job-stale");
        std::fs::create_dir_all(j3.join("runs")).unwrap();
        std::fs::write(j3.join("job.json"), "{}").unwrap();
        std::fs::write(j3.join("runs/inspect.state.json"), r#"{"done":{}}"#).unwrap();
        for p in [j3.join("job.json"), j3.join("runs/inspect.state.json")] {
            let f = std::fs::File::options().write(true).open(p).unwrap();
            f.set_modified(SystemTime::now() - Duration::from_secs(3 * 3600)).unwrap();
        }

        let now_ms = parse_iso_ms("2026-11-25T15:11:00Z").unwrap();
        let waves = scan_waves(&d, now_ms);
        assert_eq!(waves.len(), 2);

        let w1 = waves.get("job-sibling").unwrap();
        assert_eq!(w1.plan, "smoke-plan");
        assert_eq!(w1.updated_ms, parse_iso_ms("2026-11-25T15:10:00Z").unwrap());
        assert_eq!(w1.done, 4);
        assert_eq!(w1.relay_inflight, 1);
        assert_eq!(w1.pending, 0); // 5 calls - (4 done + 1 relay_inflight) = 0
        // Relay call sorted first, then done calls sorted by title
        assert!(w1.calls[0].relay);
        assert_eq!(w1.calls[0].title, "ActiveRelay");
        assert_eq!(w1.calls[0].status, "RELAY");
        let by_title: HashMap<&str, &WaveCall> = w1.calls.iter().map(|c| (c.title.as_str(), c)).collect();
        assert_eq!(by_title["Technician"].verdict.as_deref(), Some("PASS"));
        assert_eq!(by_title["Reviewer"].verdict, None);
        assert_eq!(by_title["Auditor"].verdict, None);
        assert_eq!(by_title["DoneAlready"].verdict, None);
        assert!(!by_title.contains_key("ExpiredRelay"));

        let w2 = waves.get("job-council").unwrap();
        assert_eq!(w2.plan, "council-r2");
        assert_eq!(w2.done, 1);
        assert_eq!(w2.relay_inflight, 0);
        assert_eq!(w2.pending, 2); // 3 Seat participants - 1 done = 2

        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn scans_auto_jobs_and_parses_camel_case_fields() {
        let d = std::env::temp_dir().join(format!("office-auto-jobs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let j1 = d.join("auto-login-1");
        let j2 = d.join("auto-done-2");
        std::fs::create_dir_all(&j1).unwrap();
        std::fs::create_dir_all(&j2).unwrap();
        std::fs::write(
            j1.join("auto.json"),
            r#"{
                "job": "auto-login-1",
                "task": "Fix auth flow",
                "flow": "council",
                "phase": "execute",
                "status": "running",
                "callsUsed": 7,
                "maxCalls": 25,
                "startedAt": "2026-11-25T15:10:00Z",
                "elapsedBaseMs": 12000,
                "maxMinutes": 90,
                "driverPid": 4321,
                "abortRequested": false,
                "activeCalls": {
                    "worker-1": {"role": "worker", "pid": 5001},
                    "tester-1": {"role": "tester", "pid": 5002}
                },
                "arbitration": {"ruling": "APPROVE"},
                "branch": "agy/auto-login-1",
                "worktreePath": "/tmp/wt",
                "reportPath": "",
                "needsPath": "",
                "lastError": ""
            }"#,
        )
        .unwrap();
        std::fs::write(
            j2.join("auto.json"),
            r#"{
                "job": "auto-done-2",
                "task": "Refactor cache",
                "flow": "simple",
                "phase": "report",
                "status": "done",
                "callsUsed": 4,
                "maxCalls": 25,
                "startedAt": "bad-timestamp",
                "elapsedBaseMs": 45000,
                "maxMinutes": 90,
                "driverPid": null,
                "abortRequested": true,
                "activeCalls": {},
                "reportPath": "/tmp/r2/REPORT.md",
                "lastError": "boom"
            }"#,
        )
        .unwrap();

        let jobs = scan_auto_jobs(&d);
        assert_eq!(jobs.len(), 2);
        // Running job comes first
        assert_eq!(jobs[0].job, "auto-login-1");
        assert_eq!(jobs[0].task, "Fix auth flow");
        assert_eq!(jobs[0].flow, "council");
        assert_eq!(jobs[0].phase, "execute");
        assert_eq!(jobs[0].status, "running");
        assert_eq!((jobs[0].calls_used, jobs[0].max_calls), (7, 25));
        assert_eq!(jobs[0].started_at, parse_iso_ms("2026-11-25T15:10:00Z").unwrap());
        assert_eq!((jobs[0].elapsed_base_ms, jobs[0].max_minutes), (12_000, 90));
        assert_eq!(jobs[0].driver_pid, Some(4321));
        assert!(!jobs[0].abort_requested);
        assert_eq!(jobs[0].active_calls, 2);
        assert_eq!(jobs[0].ruling.as_deref(), Some("APPROVE"));
        assert_eq!(jobs[0].branch.as_deref(), Some("agy/auto-login-1"));
        assert_eq!(jobs[0].worktree_path.as_deref(), Some("/tmp/wt"));
        assert_eq!(jobs[0].report_path, None);
        assert_eq!(jobs[0].needs_path, None);
        assert_eq!(jobs[0].last_error, None);

        assert_eq!(jobs[1].job, "auto-done-2");
        assert_eq!(jobs[1].started_at, 0);
        assert_eq!(jobs[1].driver_pid, None);
        assert!(jobs[1].abort_requested);
        assert_eq!(jobs[1].active_calls, 0);
        assert_eq!(jobs[1].report_path.as_deref(), Some("/tmp/r2/REPORT.md"));
        assert_eq!(jobs[1].last_error.as_deref(), Some("boom"));

        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn emits_auto_doc_reports_and_non_initial_alerts_without_duplicates() {
        let d = std::env::temp_dir().join(format!("office-auto-docs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let jdir = d.join("auto-doc-1");
        std::fs::create_dir_all(&jdir).unwrap();
        let report_file = jdir.join("REPORT.md");
        std::fs::write(&report_file, "# Final Report\nAll green.").unwrap();

        let job = AutoJob {
            job: "auto-doc-1".into(),
            task: "Ship feature".into(),
            flow: "council".into(),
            phase: "report".into(),
            status: "done".into(),
            ruling: Some("APPROVE".into()),
            report_path: Some(report_file.to_string_lossy().into_owned()),
            ..Default::default()
        };
        let jobs = vec![job];
        let mut seen = HashMap::new();

        // Initial poll emits Boss Inbox Report Handoff, but NO Alert
        let evs1 = auto_doc_events(&d, &jobs, &mut seen, true);
        assert_eq!(evs1.len(), 1, "{evs1:?}");
        assert!(matches!(
            &evs1[0],
            EventKind::Handoff { from, to: None, kind: ReportKind::Report, title, body, brief }
            if from == "rosso-auto:auto-doc-1"
                && title == "rosso-auto auto-doc-1: REPORT (APPROVE)"
                && body.contains("All green.")
                && brief == "Ship feature"
        ));

        // Second poll with unchanged files emits nothing (no duplicate spam)
        assert!(auto_doc_events(&d, &jobs, &mut seen, false).is_empty());

        // New NEEDS_USER_INPUT.md written later -> emits Report Handoff + Warn Alert
        let needs_file = jdir.join("NEEDS_USER_INPUT.md");
        std::fs::write(&needs_file, "Security VETO: confirm override").unwrap();
        let evs3 = auto_doc_events(&d, &jobs, &mut seen, false);
        assert_eq!(evs3.len(), 2, "{evs3:?}");
        assert!(matches!(
            &evs3[0],
            EventKind::Handoff { from, to: None, kind: ReportKind::Report, title, body, .. }
            if from == "rosso-auto:auto-doc-1"
                && title == "rosso-auto auto-doc-1: NEEDS_USER_INPUT"
                && body.contains("Security VETO")
        ));
        assert!(matches!(
            &evs3[1],
            EventKind::Alert(Alert { level: AlertLevel::Warn, code, message, .. })
            if code == "rosso_needs_input" && message.contains("auto-doc-1")
        ));

        // Unchanged on next poll -> nothing
        assert!(auto_doc_events(&d, &jobs, &mut seen, false).is_empty());

        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn read_rosso_doc_blocks_symlinks_and_escapes() {
        let d = tmp("rosso_sec");
        let outside = tmp("rosso_outside");
        let secret = outside.join("secret.md");
        std::fs::write(&secret, "top secret").unwrap();

        let inside = d.join("job1").join("REPORT.md");
        std::fs::create_dir_all(inside.parent().unwrap()).unwrap();
        std::fs::write(&inside, "ok report").unwrap();

        let link = d.join("job1").join("link.md");
        std::os::unix::fs::symlink(&secret, &link).unwrap();

        assert_eq!(read_rosso_doc(&d, &inside).as_deref(), Some("ok report"));
        assert!(read_rosso_doc(&d, &secret).is_none());
        assert!(read_rosso_doc(&d, &link).is_none());
        assert!(!valid_job_name(""));
        assert!(!valid_job_name("../escape"));
        assert!(!valid_job_name("a/b"));
        assert!(!valid_job_name("a\\b"));

        let _ = std::fs::remove_dir_all(&d);
        let _ = std::fs::remove_dir_all(&outside);
    }

    #[test]
    fn auto_doc_events_emits_queue_tickets_for_queued_jobs() {
        let d = tmp("rosso_q");
        let jobs = vec![AutoJob {
            job: "q-job".into(),
            status: "queued".into(),
            started_at: 1234,
            ..Default::default()
        }];
        let mut seen = HashMap::new();
        let evs = auto_doc_events(&d, &jobs, &mut seen, false);
        assert!(evs.iter().any(|e| matches!(e, EventKind::QueueTickets(m) if m.contains_key("rosso-auto:q-job"))));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn oversized_line_emits_warn_and_skips_until_newline() {
        let d = tmp("rosso_bigline");
        let job = d.join("j1");
        std::fs::create_dir_all(&job).unwrap();
        std::fs::write(job.join("job.json"), "{}").unwrap();
        let lb = job.join("logbook.jsonl");
        {
            let mut f = std::fs::File::create(&lb).unwrap();
            let big = vec![b'x'; MAX_LINE_CHUNK + 128];
            f.write_all(&big).unwrap();
            f.write_all(b"\n{\"from\":\"Inspector\",\"to\":[\"CEO\"],\"type\":\"Report\"}\n").unwrap();
        }

        let mut t = Tails::default();
        let evs1 = poll(&d, &mut t, false);
        assert!(evs1.iter().any(|e| matches!(e, EventKind::Alert(Alert { level: AlertLevel::Warn, code, .. }) if code == "rosso_oversized_line")));
        assert!(t.skip_until_nl.contains(&lb));

        let evs2 = poll(&d, &mut t, false);
        assert!(!t.skip_until_nl.contains(&lb));
        assert!(evs2.iter().any(|e| matches!(e, EventKind::RossoMail { from_title, .. } if from_title == "Inspector")));
        assert!(poll(&d, &mut t, false).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn transient_job_json_absence_preserves_offset_and_prunes_after_five_misses() {
        let d = tmp("rosso_transient");
        let job = d.join("j1");
        std::fs::create_dir_all(&job).unwrap();
        let jj = job.join("job.json");
        std::fs::write(&jj, "{}").unwrap();
        let lb = job.join("logbook.jsonl");
        std::fs::write(&lb, "{\"from\":\"Old\",\"to\":[\"CEO\"],\"type\":\"Memo\"}\n").unwrap();

        let mut t = Tails::default();
        assert!(poll(&d, &mut t, true).is_empty());
        assert!(t.offsets.contains_key(&lb));

        // Transiently remove job.json for 4 polls: offset must be retained.
        std::fs::remove_file(&jj).unwrap();
        for expected_miss in 1..=4 {
            assert!(poll(&d, &mut t, false).is_empty());
            assert_eq!(t.missed_polls.get(&lb).copied(), Some(expected_miss));
            assert!(t.offsets.contains_key(&lb));
        }

        // Restore job.json and append a new line: resumes without replaying "Old".
        std::fs::write(&jj, "{}").unwrap();
        let mut f = std::fs::OpenOptions::new().append(true).open(&lb).unwrap();
        writeln!(f, "{{\"from\":\"New\",\"to\":[\"CEO\"],\"type\":\"Memo\"}}").unwrap();
        let evs = poll(&d, &mut t, false);
        assert_eq!(evs.len(), 1);
        assert!(matches!(&evs[0], EventKind::RossoMail { from_title, .. } if from_title == "New"));
        assert!(!t.missed_polls.contains_key(&lb));

        // Remove job.json for 5 missed polls: offsets, skip_until_nl, missed_polls are pruned together.
        t.skip_until_nl.insert(lb.clone());
        std::fs::remove_file(&jj).unwrap();
        for _ in 0..5 {
            let _ = poll(&d, &mut t, false);
        }
        assert!(!t.offsets.contains_key(&lb));
        assert!(!t.skip_until_nl.contains(&lb));
        assert!(!t.missed_polls.contains_key(&lb));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn pruned_job_reappearing_starts_at_eof_without_replay() {
        let d = tmp("rosso_pruned_reappear");
        let job = d.join("j1");
        std::fs::create_dir_all(&job).unwrap();
        let jj = job.join("job.json");
        std::fs::write(&jj, "{}").unwrap();
        let lb = job.join("logbook.jsonl");
        std::fs::write(&lb, "{\"from\":\"Old\",\"to\":[\"CEO\"],\"type\":\"Memo\"}\n").unwrap();

        let mut t = Tails::default();
        assert!(poll(&d, &mut t, true).is_empty());

        // Miss 5 polls -> offset is pruned.
        std::fs::remove_file(&jj).unwrap();
        for _ in 0..5 {
            assert!(poll(&d, &mut t, false).is_empty());
        }
        assert!(!t.offsets.contains_key(&lb));
        assert!(t.pruned.contains(&lb));

        // job.json comes back -> starts at current EOF, no history replay.
        std::fs::write(&jj, "{}").unwrap();
        assert!(poll(&d, &mut t, false).is_empty());
        assert!(!t.pruned.contains(&lb));

        // Subsequent new line is tailed normally.
        let mut f = std::fs::OpenOptions::new().append(true).open(&lb).unwrap();
        writeln!(f, "{{\"from\":\"After\",\"to\":[\"CEO\"],\"type\":\"Memo\"}}").unwrap();
        let evs = poll(&d, &mut t, false);
        assert_eq!(evs.len(), 1);
        assert!(matches!(&evs[0], EventKind::RossoMail { from_title, .. } if from_title == "After"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn wave_and_auto_scan_cache_hit() {
        let d = tmp("rosso_cache");
        let j = d.join("job-cache");
        std::fs::create_dir_all(j.join("runs")).unwrap();
        std::fs::write(j.join("job.json"), "{}").unwrap();
        let state_p = j.join("runs/p1.state.json");
        let valid_state = r#"{"updated":"2026-11-25T15:10:00Z","done":{"Tech":{"status":"OK"}}}"#;
        std::fs::write(&state_p, valid_state).unwrap();
        let state_mtime = std::fs::metadata(&state_p).unwrap().modified().unwrap();

        let auto_p = j.join("auto.json");
        let valid_auto = r#"{"job":"job-cache","task":"Cache test","status":"running"}"#;
        std::fs::write(&auto_p, valid_auto).unwrap();
        let auto_mtime = std::fs::metadata(&auto_p).unwrap().modified().unwrap();

        let now_ms = parse_iso_ms("2026-11-25T15:11:00Z").unwrap();
        let mut wave_cache = WaveCache::default();
        let mut auto_cache = HashMap::new();
        let w1 = scan_waves_cached(&d, now_ms, &mut wave_cache);
        let a1 = scan_auto_jobs_cached(&d, &mut auto_cache);
        assert_eq!(w1.len(), 1);
        assert_eq!(a1.len(), 1);

        // Overwrite with invalid JSON of the exact same byte length & restore mtime:
        // cached scans must hit and return the cached snapshots without re-parsing.
        let bad_state = "!".repeat(valid_state.len());
        std::fs::write(&state_p, bad_state).unwrap();
        std::fs::File::options().write(true).open(&state_p).unwrap().set_modified(state_mtime).unwrap();

        let bad_auto = "!".repeat(valid_auto.len());
        std::fs::write(&auto_p, bad_auto).unwrap();
        std::fs::File::options().write(true).open(&auto_p).unwrap().set_modified(auto_mtime).unwrap();

        let w2 = scan_waves_cached(&d, now_ms, &mut wave_cache);
        let a2 = scan_auto_jobs_cached(&d, &mut auto_cache);
        assert_eq!(w2, w1);
        assert_eq!(a2, a1);
        let _ = std::fs::remove_dir_all(&d);
    }
}
