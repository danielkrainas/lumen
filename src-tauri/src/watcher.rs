//! Filesystem watching: debounces `notify` events and feeds changed paths to
//! the indexer.

use crate::scanner::Job;
use crossbeam_channel::{unbounded, Sender};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub struct LibraryWatcher {
    _watcher: RecommendedWatcher,
}

pub fn start(roots: &[PathBuf], cache_dir: PathBuf, index_tx: Sender<Job>) -> Option<LibraryWatcher> {
    let (tx, rx) = unbounded::<PathBuf>();
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        let Ok(ev) = res else { return };
        // Close-after-write tells us a copy finished; plain opens/reads are noise.
        let relevant = matches!(
            ev.kind,
            EventKind::Create(_)
                | EventKind::Remove(_)
                | EventKind::Modify(_)
                | EventKind::Access(notify::event::AccessKind::Close(notify::event::AccessMode::Write))
        );
        if relevant {
            for p in ev.paths {
                let _ = tx.send(p);
            }
        }
    })
    .map_err(|e| log::warn!("file watcher unavailable: {e}"))
    .ok()?;

    for r in roots {
        if let Err(e) = watcher.watch(r, RecursiveMode::Recursive) {
            log::warn!("cannot watch {}: {e}", r.display());
        }
    }

    // Debounce: wait until events have been quiet for a moment, then send one batch.
    std::thread::Builder::new()
        .name("watch-debounce".into())
        .spawn(move || {
            while let Ok(first) = rx.recv() {
                let mut batch: HashSet<PathBuf> = HashSet::new();
                batch.insert(first);
                let started = Instant::now();
                loop {
                    match rx.recv_timeout(Duration::from_millis(1200)) {
                        Ok(p) => {
                            batch.insert(p);
                            if started.elapsed() > Duration::from_secs(10) {
                                break; // steady stream (e.g. big copy): flush periodically
                            }
                        }
                        Err(crossbeam_channel::RecvTimeoutError::Timeout) => break,
                        Err(_) => return,
                    }
                }
                let paths: Vec<PathBuf> = batch
                    .into_iter()
                    .filter(|p| !p.starts_with(&cache_dir))
                    .filter(|p| {
                        !p.file_name()
                            .and_then(|n| n.to_str())
                            .map(|n| n.starts_with('.') || n.ends_with(".lumen-part"))
                            .unwrap_or(false)
                    })
                    .collect();
                if !paths.is_empty() && index_tx.send(Job::Paths(paths)).is_err() {
                    return;
                }
            }
        })
        .ok()?;

    Some(LibraryWatcher { _watcher: watcher })
}
