use super::*;

pub const FRAME_INTERVAL: Duration = Duration::from_nanos(16_666_667);
const MAX_PREDICTION_MS: f64 = 100.;

// Media reports remain the authority for discrete script actions. Between reports,
// only the already-started window motion advances, with a short, bounded prediction.
pub struct MediaClock { media_ms: u64, received: bool, anchor: Instant }
impl MediaClock {
    pub fn new(now: Instant) -> Self { Self { media_ms: 0, received: false, anchor: now } }
    pub fn confirm(&mut self, time: u64, now: Instant) {
        if !self.received || time > self.media_ms {
            self.media_ms = time; self.anchor = now; self.received = true;
        }
    }
    pub fn sample(&self, now: Instant, barrier: u64) -> f64 {
        let elapsed = if self.received { now.saturating_duration_since(self.anchor).as_secs_f64() * 1000. } else { 0. };
        (self.media_ms as f64 + elapsed.min(MAX_PREDICTION_MS)).min(barrier as f64)
    }
}

pub struct Wake(HANDLE);
// Win32 event handles can be signalled and waited from different threads. Arc
// keeps this handle alive until both the reader and the event loop are finished.
unsafe impl Send for Wake {}
unsafe impl Sync for Wake {}
impl Wake { pub fn notify(&self) { unsafe { SetEvent(self.0); } } }
impl Drop for Wake { fn drop(&mut self) { unsafe { CloseHandle(self.0); } } }

pub struct Waiter { pub wake: Arc<Wake>, timer: HANDLE }
impl Waiter {
    pub fn new() -> Result<Self, String> { unsafe {
        let event = CreateEventW(std::ptr::null(), 0, 0, std::ptr::null());
        if event.is_null() { return Err(format!("event_clock_unavailable:{}", GetLastError())); }
        let wake = Arc::new(Wake(event));
        let timer = CreateWaitableTimerExW(std::ptr::null(), std::ptr::null(), CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS);
        if timer.is_null() { return Err(format!("event_clock_unavailable:{}", GetLastError())); }
        Ok(Self { wake, timer })
    } }
    pub fn wait(&self, deadline: Option<Instant>) -> Result<(), String> { unsafe {
        let result = if let Some(deadline) = deadline {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() { return Ok(()); }
            // One-shot high-resolution waits avoid the ~15.6 ms rounding of
            // recv_timeout/Sleep. No global timer-resolution changes or busy loop.
            let due = -((remaining.as_nanos() / 100).max(1).min(i64::MAX as u128) as i64);
            if SetWaitableTimer(self.timer, &due, 0, None, std::ptr::null(), 0) == 0 {
                return Err(format!("event_clock_failed:{}", GetLastError()));
            }
            let handles = [self.wake.0, self.timer];
            WaitForMultipleObjects(2, handles.as_ptr(), 0, 20)
        } else {
            CancelWaitableTimer(self.timer);
            WaitForSingleObject(self.wake.0, 20)
        };
        if result == WAIT_FAILED { Err(format!("event_clock_failed:{}", GetLastError())) } else { Ok(()) }
    } }
}
impl Drop for Waiter { fn drop(&mut self) { unsafe { CancelWaitableTimer(self.timer); CloseHandle(self.timer); } } }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn media_prediction_is_bounded_and_cannot_execute_future_actions() {
        let start = Instant::now(); let mut clock = MediaClock::new(start);
        assert_eq!(clock.sample(start + Duration::from_secs(1), 1000), 0.);
        clock.confirm(1000, start);
        assert_eq!(clock.sample(start + Duration::from_millis(16), 2000), 1016.);
        assert_eq!(clock.sample(start + Duration::from_millis(500), 2000), 1100.);
        assert_eq!(clock.sample(start + Duration::from_millis(80), 1050), 1050.);
        // Duplicate/stale reports must not renew a stalled media clock.
        clock.confirm(1000, start + Duration::from_millis(500));
        clock.confirm(900, start + Duration::from_millis(500));
        assert_eq!(clock.sample(start + Duration::from_millis(580), 2000), 1100.);
        clock.confirm(1600, start + Duration::from_millis(600));
        assert_eq!(clock.sample(start + Duration::from_millis(610), 2000), 1610.);
    }
    #[test]
    fn command_wakeup_interrupts_a_frame_wait() {
        let waiter = Waiter::new().unwrap();
        waiter.wake.notify();
        waiter.wait(Some(Instant::now() + Duration::from_secs(1))).unwrap();
        assert_eq!(unsafe { WaitForSingleObject(waiter.wake.0, 0) }, WAIT_TIMEOUT);
    }
}
