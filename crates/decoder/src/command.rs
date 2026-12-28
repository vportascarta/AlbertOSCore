//! Options données à `ffmpeg`. Aucune ne vient d'un module, d'un réglage ou du modèle.

use std::process::Command;

use albertos_link::media::{Input, RATE, Work};

use crate::program;

/// Attente d'un serveur muet, en microsecondes.
const PATIENCE: &str = "15000000";
/// Durée examinée avant de lire une caméra : la suivante arrive déjà.
const GLANCE: &str = "1000000";

/// Prépare `ffmpeg` pour `work`. `port` mène à AlbertOS, `sound` est le port où va le son
/// d'un film.
pub fn build(input: &Input, work: &Work, port: Option<u16>, sound: Option<u16>) -> Command {
    let probe = *work == Work::Probe;
    let mut command = program(if probe { "ffprobe" } else { "ffmpeg" });
    command.args(["-hide_banner", "-loglevel", "level+verbose"]);
    if !probe {
        command.args(["-nostdin", "-threads", "2"]);
        let start = match *work {
            Work::Still { start, .. } | Work::Sound { start } | Work::Film { start, .. } => start,
            Work::Probe | Work::Text => 0.0,
        };
        if start > 0.0 {
            command.args(["-ss", &format!("{start:.3}")]);
        }
    }
    source(
        &mut command,
        input,
        matches!(work, Work::Film { live: true, .. }),
        port,
    );
    result(&mut command, work, sound);
    command
}

fn source(command: &mut Command, input: &Input, live: bool, port: Option<u16>) {
    let port = port.unwrap_or_default();
    let address = match input {
        Input::Web { url, headers } => {
            let list = "http,https,tls,tcp,httpproxy,crypto,data";
            command.args(["-protocol_whitelist", list, "-rw_timeout", PATIENCE]);
            command.args(["-http_proxy", &format!("http://127.0.0.1:{port}")]);
            let headers = headers
                .iter()
                .filter(|(name, value)| !format!("{name}{value}").contains(['\r', '\n']))
                .fold(String::new(), |all, (name, value)| {
                    all + name + ": " + value + "\r\n"
                });
            if !headers.is_empty() {
                command.args(["-headers", &headers]);
            }
            url.clone()
        }
        Input::Camera { account, path } => {
            // En UDP, le son et l'image passeraient à côté d'AlbertOS.
            command.args(["-protocol_whitelist", "rtsp,rtp,tcp"]);
            command.args(["-rtsp_transport", "tcp", "-timeout", PATIENCE]);
            command.args(["-analyzeduration", GLANCE]);
            if live {
                command.args(["-fflags", "nobuffer", "-flags", "low_delay"]);
            }
            format!("rtsp://{account}127.0.0.1:{port}{path}")
        }
        Input::File { path } => {
            command.args(["-protocol_whitelist", "file"]);
            format!("file:{path}")
        }
    };
    command.args(["-i", &address]);
}

fn result(command: &mut Command, work: &Work, sound: Option<u16>) {
    let rate = RATE.to_string();
    let pcm = ["-c:a", "pcm_s16le", "-ac", "2", "-ar", &rate, "-f", "s16le"];
    match work {
        // Lu sans `ffmpeg`.
        Work::Text => {}
        Work::Probe => {
            command.args([
                "-show_format",
                "-show_streams",
                "-show_chapters",
                "-of",
                "json",
            ]);
        }
        Work::Still { width, height, .. } => {
            let fit = format!(
                "scale=w='min({width},iw)':h='min({height},ih)':force_original_aspect_ratio=decrease"
            );
            command.args(["-map", "0:v:0", "-frames:v", "1", "-vf", &fit]);
            command.args(["-c:v", "mjpeg", "-q:v", "4", "-f", "image2pipe", "pipe:1"]);
        }
        Work::Sound { .. } => {
            command.args(["-map", "0:a:0"]).args(pcm).arg("pipe:1");
        }
        Work::Film {
            width,
            height,
            rate,
            ..
        } => {
            let picture = format!("fps={rate},scale={width}:{height},format=rgb24");
            command.args(["-map", "0:v:0", "-vf", &picture]);
            command.args(["-c:v", "rawvideo", "-f", "rawvideo", "pipe:1"]);
            if let Some(port) = sound {
                command.args(["-map", "0:a:0"]).args(pcm);
                command.arg(format!("tcp://127.0.0.1:{port}"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(input: &Input, work: &Work) -> String {
        let command = build(input, work, Some(7), None);
        let words = command.get_args().map(|word| word.to_string_lossy());
        words.collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn une_camera_passe_par_la_boucle_locale() {
        let input = Input::Camera {
            account: "a:b%40@".to_owned(),
            path: "/stream8".to_owned(),
        };
        let line = line(&input, &Work::Sound { start: 0.0 });
        assert!(
            line.contains("-i rtsp://a:b%40@127.0.0.1:7/stream8 "),
            "{line}"
        );
        assert!(line.contains("-rtsp_transport tcp"));
        assert!(!line.contains("-ss"));
    }

    #[test]
    fn un_en_tete_ne_peut_pas_en_cacher_un_autre() {
        let input = Input::Web {
            url: "https://a.ca/x".to_owned(),
            headers: vec![
                ("Range".to_owned(), "x\r\nHost: b.ca".to_owned()),
                ("X-Jeton".to_owned(), "1".to_owned()),
            ],
        };
        let line = line(&input, &Work::Sound { start: 12.5 });
        assert!(line.contains("-headers X-Jeton: 1\r\n") && !line.contains("b.ca"));
        assert!(line.contains("-ss 12.500") && line.contains("-http_proxy http://127.0.0.1:7"));
    }
}
