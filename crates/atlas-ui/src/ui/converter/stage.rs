//! States of the sheet the image lab photographs, reached without running an engine.
use super::*;

/// Shows `state` with the first `count` files of the selection already dealt with.
pub(crate) fn show(app: &mut App, state: &str, done: usize) {
    let Some(session) = app.converter.as_mut() else {
        return;
    };
    let sources = session.sources.clone();
    match state {
        "actions" => session.set_mode(Mode::Actions),
        "running" | "reduced" => {
            session.phase = Phase::Running {
                cancel: Arc::default(),
                done,
                total: sources.len(),
                active: sources.iter().skip(done).take(2).cloned().collect(),
                finished: sources.iter().take(done).cloned().collect(),
            };
            session.minimized = state == "reduced";
        }
        "done" => {
            let extension = session.catalog[session.selected].target.extension;
            let outcomes = sources.into_iter().enumerate().map(|(index, source)| {
                if index < done {
                    let output = source.with_extension(extension);
                    // A picture that exists, for its thumbnail.
                    let _ = image::open(&source).map(|image| image.to_rgb8().save(&output));
                    Outcome::Created { source, output }
                } else {
                    // What a French Windows says of a file that is not to be read.
                    let error = "Accès refusé. (os error 5)".into();
                    Outcome::Failed { source, error }
                }
            });
            session.finish(Report {
                outcomes: outcomes.collect(),
            });
        }
        "engines" => {
            session.locked = vec![Tool::Magick];
            session.installers.insert(
                Tool::Magick,
                ToolInstallRequest {
                    provider_dir: PathBuf::new(),
                    tool: atlas_model::ext_model::ToolSpec {
                        download_bytes: 24_300_000,
                        installed_bytes: 61_200_000,
                        license: "ImageMagick License".into(),
                        ..Default::default()
                    },
                },
            );
        }
        "installing" => {
            session.package = Some(PackageJob {
                tool: Tool::Magick,
                cancel: Arc::default(),
                progress: tool_package::Progress::Download {
                    bytes: 15_100_000,
                    total: Some(24_300_000),
                },
            });
        }
        _ => {}
    }
}
