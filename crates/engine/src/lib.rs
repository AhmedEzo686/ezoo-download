//! Ezoo Download engine.
//!
//! * `segments`       – splitting a file between connections (dynamic segmentation)
//! * `http_download`  – multi-connection downloader with resume and retries
//! * `hls`            – .m3u8 video streams (AES-128 supported, DRM refused)
//! * `manager`        – queue, scheduler, speed meter, persistence
//!
//! The UI only needs [`Manager`].

pub mod aria2;
pub mod category;
pub mod checksum;
pub mod clip;
pub mod clipserve;
pub mod config;
pub mod debrid;
pub mod ef2;
pub mod fileio;
pub mod filename;
pub mod bt;
pub mod ftp;
pub mod grabber;
pub mod hls;
pub mod http;
pub mod http_download;
pub mod limiter;
pub mod m3u8;
pub mod manager;
pub mod model;
pub mod mux;
pub mod remotezip;
pub mod secret;
pub mod segments;
pub mod selfupdate;
pub mod store;
pub mod sync;
pub mod system;
pub mod tools;
pub mod torrent;
pub mod unzip;
pub mod ytdlp;

/// the HTTP library of the engine, for callers that hand its client around
pub use reqwest;
pub use config::{AfterDone, Schedule, Settings};
pub use manager::{default_data_dir, ClipSource, DetailsEdit, Event, Manager, PreviewSource, TORRENT_DRY_TEXT};
pub use model::*;
