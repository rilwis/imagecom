//! Runs one job per CPU core, but holds back when the images in flight are very large.

use crate::compress::{process, Report, Settings};
use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};

pub struct Job {
    pub id: u64,
    pub path: PathBuf,
    pub settings: Settings,
    pub previous: Option<Report>,
}

pub enum Event {
    Started(u64),
    Finished(u64, Result<Report, String>),
}

#[derive(Default)]
struct Shared {
    jobs: Mutex<VecDeque<Job>>,
    added: Condvar,
    pixels: Mutex<u64>,
    released: Condvar,
}

pub struct Queue(Arc<Shared>);

struct Reservation<'a>(&'a Shared, u64);

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        *self.0.pixels.lock().unwrap() -= self.1;
        self.0.released.notify_all();
    }
}

impl Shared {
    /// Waits until `pixels` more fit in the budget. One image always may run.
    fn reserve(&self, pixels: u64, budget: u64) -> Reservation<'_> {
        let cost = pixels.min(budget);
        let mut used = self.released.wait_while(self.pixels.lock().unwrap(), |used| *used > 0 && *used + cost > budget).unwrap();
        *used += cost;
        Reservation(self, cost)
    }
}

impl Queue {
    /// `notify` runs on worker threads.
    pub fn new(notify: impl Fn(Event) + Clone + Send + 'static) -> Queue {
        let shared = Arc::new(Shared::default());
        let mut memory = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        let _ = unsafe { GlobalMemoryStatusEx(&mut memory) };
        // A job peaks near 25 bytes per pixel, so this caps use at about 1/5 of RAM.
        let budget = (memory.ullTotalPhys / 128).max(1);
        for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get()) {
            let (shared, notify) = (shared.clone(), notify.clone());
            std::thread::spawn(move || {
                unsafe {
                    // The Recycle Bin only works from a single-threaded apartment.
                    let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                    let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
                }
                loop {
                    let mut jobs = shared.added.wait_while(shared.jobs.lock().unwrap(), |j| j.is_empty()).unwrap();
                    let job = jobs.pop_front().unwrap();
                    drop(jobs);
                    let run = || {
                        process(&job.path, job.settings, job.previous.as_ref(), |pixels| {
                            let reservation = shared.reserve(pixels, budget);
                            notify(Event::Started(job.id));
                            reservation
                        })
                    };
                    let result = catch_unwind(AssertUnwindSafe(run)).unwrap_or(Err("Can't compress the image".into()));
                    notify(Event::Finished(job.id, result));
                }
            });
        }
        Queue(shared)
    }

    pub fn add(&self, job: Job) {
        self.0.jobs.lock().unwrap().push_back(job);
        self.0.added.notify_one();
    }
}
