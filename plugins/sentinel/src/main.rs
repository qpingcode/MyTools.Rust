//! Sentinel watches the computer with PowerShell guard scripts in its folder
//! (`<data>/sentinel/guards/*.guard.ps1`): each guard's Check runs when MyTools starts and on
//! its interval, and its Fix runs as its mode and cooldown allow. `sn` lists the guards.
mod engine;
mod files;
mod guard;
mod history;
mod ids;
mod jobs;
mod policy;
mod runner;
mod scheduler;
mod store;
mod view;

use engine::{Refused, Shared};
use jobs::Request;
use mytools_plugin_api::{PluginActionRequest, PluginEffect, SearchResponse, i18n::Catalog, log};
use std::sync::{Arc, Mutex};
use store::{Paths, Status};

fn main() -> std::io::Result<()> {
    mytools_plugin_api::crash::install();
    let catalog: &'static Catalog = Box::leak(Box::new(
        Catalog::for_language(
            include_str!("../locales/en.json"),
            include_str!("../locales/zh-CN.json"),
        )
        .unwrap(),
    ));
    let paths = Paths::new(mytools_plugin_api::dirs::plugin("sentinel"));
    if let Err(error) = files::prepare(&paths, catalog) {
        log::error("sentinel.prepare_failed", error.to_string());
    }
    let runner = Arc::new(runner::PowerShell {
        runner: paths.runner.clone(),
    });
    let shared: Shared = Arc::new(Mutex::new(engine::Engine::new(paths, runner)));
    scheduler::start(shared.clone(), catalog);
    mytools_plugin_api::serve_interactive(
        |query| view::search(&engine::lock(&shared), query, catalog, jobs::now()),
        |request| act(&shared, request, catalog),
    )
}

fn act(shared: &Shared, request: PluginActionRequest, catalog: &'static Catalog) -> SearchResponse {
    let key = request.item.unwrap_or_default();
    match request.command.as_str() {
        "check" => run(shared, &key, Request::Check, catalog),
        "fix" => run(shared, &key, Request::Fix, catalog),
        "pause" | "resume" => {
            let pause = request.command == "pause";
            engine::lock(shared).set_paused(&key, pause, jobs::now());
            refresh(catalog.get(if pause { "paused" } else { "resumed" }))
        }
        "history" => search(history::query(&key)),
        "back" => search(String::new()),
        "edit" => match engine::lock(shared)
            .find(&key)
            .map(|guard| guard.file.clone())
        {
            Some(file) => shown(files::edit(&file), catalog),
            None => error(catalog.get("missing")),
        },
        "folder" => {
            let folder = engine::lock(shared).paths.guards.clone();
            let _ = std::fs::create_dir_all(&folder);
            open(&folder, catalog)
        }
        "new" => {
            let folder = engine::lock(shared).paths.guards.clone();
            match files::new_guard(&folder) {
                Ok(file) => shown(files::edit(&file), catalog),
                Err(failure) => {
                    error(&catalog.format("new.error", &[("error", &failure.to_string())]))
                }
            }
        }
        _ => error(catalog.get("missing")),
    }
}

/// Runs the guard while the launcher waits, then shows the refreshed list.
fn run(shared: &Shared, key: &str, request: Request, catalog: &'static Catalog) -> SearchResponse {
    match jobs::run(shared, key, request, false, catalog) {
        Ok(record) => refresh(&match record.status {
            Status::Healthy => catalog.get("done.healthy").to_owned(),
            _ => catalog.format("done.problem", &[("reason", &record.reason)]),
        }),
        Err(Refused::Busy) => refresh(catalog.get("busy")),
        Err(Refused::Missing | Refused::Invalid) => error(catalog.get("missing")),
    }
}

fn open(path: &std::path::Path, catalog: &Catalog) -> SearchResponse {
    shown(files::open(path), catalog)
}

/// Hides the launcher once a window opened; shows why it did not.
fn shown(result: Result<(), String>, catalog: &Catalog) -> SearchResponse {
    match result {
        Ok(()) => SearchResponse {
            effect: Some(PluginEffect::hide()),
            ..Default::default()
        },
        Err(failure) => error(&catalog.format("open.error", &[("error", &failure)])),
    }
}

/// Opens this plugin's search on `query`.
fn search(query: String) -> SearchResponse {
    SearchResponse {
        effect: Some(PluginEffect {
            search_query: Some(query),
            ..PluginEffect::stay()
        }),
        ..Default::default()
    }
}

fn refresh(message: &str) -> SearchResponse {
    SearchResponse {
        effect: Some(PluginEffect {
            refresh: true,
            message: message.into(),
            ..PluginEffect::stay()
        }),
        ..Default::default()
    }
}

fn error(message: &str) -> SearchResponse {
    SearchResponse {
        error: Some(message.into()),
        ..Default::default()
    }
}
