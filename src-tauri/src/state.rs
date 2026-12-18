//! Application state management
//!
//! This module handles the global application state, including system monitoring
//! and process tracking capabilities.

use crate::monitoring::{ProcessMonitor, SystemMonitor};
use std::sync::Mutex;
use sysinfo::{Disks, Networks, System};

/// Global application state
///
/// Maintains thread-safe access to system information and monitoring components
#[derive(Debug)]
pub struct AppState {
    /// Icons are resolved separately from the sampling loop.
    pub icons: Mutex<crate::native_icons::IconCache>,
    pub hub: Mutex<crate::sampling::Hub>,
    pub gpu: Mutex<crate::gpu::GpuMonitor>,
    /// System information handler
    pub sys: Mutex<System>,
    /// Networks information handler
    pub networks: Mutex<Networks>,
    /// Networks information handler
    pub disks: Mutex<Disks>,
    /// Process monitoring component
    pub process_monitor: Mutex<ProcessMonitor>,
    /// System statistics monitoring component
    pub system_monitor: Mutex<SystemMonitor>,
    pub limiter: Mutex<crate::limiter::Limiter>,
    pub gpu_clients: Mutex<crate::monitoring::GpuClients>,
    /// Separate from the limiter's sampler: each needs its own interval.
    pub consumers: Mutex<crate::consumers::Consumers>,
}

impl AppState {
    /// Creates a new instance of the application state
    ///
    /// Initializes system monitoring and process tracking components
    ///
    /// # Returns
    ///
    /// A new `AppState` instance with initialized monitors
    pub fn new() -> Self {
        let sys = System::new_all();
        let disks = Disks::new_with_refreshed_list();
        let networks = Networks::new_with_refreshed_list();

        Self {
            icons: Mutex::new(crate::native_icons::IconCache::default()),
            hub: Mutex::new(crate::sampling::Hub::default()),
            gpu: Mutex::new(crate::gpu::GpuMonitor::default()),
            process_monitor: Mutex::new(ProcessMonitor::new()),
            system_monitor: Mutex::new(SystemMonitor::new(&networks)),
            limiter: Mutex::new(crate::limiter::Limiter::default()),
            gpu_clients: Mutex::new(crate::monitoring::GpuClients::default()),
            consumers: Mutex::new(crate::consumers::Consumers::default()),
            sys: Mutex::new(sys),
            disks: Mutex::new(disks),
            networks: Mutex::new(networks),
        }
    }
}
