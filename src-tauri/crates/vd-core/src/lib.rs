//! vd-core: VoiceDeck's platform-independent core.
//!
//! Everything here must compile and test without audio drivers or
//! Windows-specific SDKs so it runs on any CI host. OS integration
//! (cpal capture, WASAPI loopback) lives in the `voicedeck` app crate.
pub mod audio;
