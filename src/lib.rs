#![forbid(unsafe_code)]

//! Tells when scheduled jobs run, the way the system that starts them does.
//!
//! [`source`] finds files and hands them to the reader of their format. Each
//! schedule becomes a [`job::Job`], whose runs come from [`engine`] or, for
//! Kubernetes, from [`kubernetes`]. Only [`cli`] prints.

pub mod check;
pub mod civil;
pub mod cli;
pub mod cron;
pub mod crontab;
pub mod engine;
pub mod finding;
pub mod found;
pub mod github;
pub mod job;
pub mod kubernetes;
pub mod manifest;
pub mod report;
pub mod source;
pub mod systemd;
pub mod timer;
pub mod unit;
pub mod user;
pub mod vixie;
pub mod words;
pub mod workflow;
pub mod yaml;
pub mod zone;
