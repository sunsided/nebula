//! Measures how long the GPU works on the bake, and turns that into a tile budget.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use eframe::wgpu;

/// The features that the timer needs. Without them, the budget follows the frame time.
pub const FEATURES: wgpu::Features =
    wgpu::Features::TIMESTAMP_QUERY.union(wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS);

/// Frame time in seconds that is too long for 60 frames per second, with room for jitter.
const LATE_FRAME: f32 = 0.022;
/// The same for a screen with 30 frames per second.
const LATE_SLOW_FRAME: f32 = 0.045;
/// Number of frames in a row that prove a wrong guess about the screen. The small image of the flow
/// needs about half of them to shrink.
const PATIENCE: u32 = 60;
/// Bytes for two timestamps.
const BYTES: u64 = 16;
/// Limits for the number of tiles in one frame.
const TILES: std::ops::RangeInclusive<f32> = 1.0..=4000.0;

/// Chooses the number of tiles for each frame, so that the bake stays within a time limit.
pub struct Timer {
    /// `None` if the device has no timestamps.
    queries: Option<Queries>,
    /// Chooses the budget without timestamps.
    pace: Pace,
    /// Peak GPU time of one tile in milliseconds. Fades slowly, never 0.
    cost: f32,
}

/// A budget that follows the frame time.
struct Pace {
    /// Tiles for the next frame.
    tiles: f32,
    /// Growth of the budget for each frame in time.
    rise: f32,
    /// True if the screen shows only about 30 frames per second.
    slow: bool,
    /// Number of frames in a row that disagree with `slow`.
    doubts: u32,
}

/// The objects for one measurement at a time.
struct Queries {
    /// Start and end time.
    set: wgpu::QuerySet,
    /// Receives the times on the GPU.
    resolve: wgpu::Buffer,
    /// Carries the times to the CPU.
    read: wgpu::Buffer,
    /// Set by the driver when `read` is ready.
    ready: Arc<AtomicBool>,
    /// Tiles in the measurement that is on its way. `None` if there is none.
    pending: Option<u32>,
    /// Nanoseconds for each tick.
    period: f32,
}

impl Timer {
    /// Makes a timer that starts with a small budget.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let queries = device.features().contains(FEATURES).then(|| Queries {
            set: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("bake time"),
                ty: wgpu::QueryType::Timestamp,
                count: 2,
            }),
            resolve: buffer(
                device,
                wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            ),
            read: buffer(
                device,
                wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            ),
            ready: Arc::default(),
            pending: None,
            period: queue.get_timestamp_period(),
        });

        Self {
            queries,
            pace: Pace::new(),
            cost: 1.0,
        }
    }

    /// Tiles for this frame. `limit` is the GPU time in milliseconds, `frame` the last frame time
    /// in seconds.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the value is clamped to a small positive range"
    )]
    pub fn budget(&mut self, limit: f32, frame: f32) -> u32 {
        let wanted = if let Some(queries) = &mut self.queries {
            if let Some((tiles, ms)) = queries.take() {
                // Dense gas costs far more than empty sky, so the most expensive tiles count.
                self.cost = (ms / tiles).max(self.cost * 0.97);
            }
            limit / self.cost
        } else {
            self.pace.next(frame)
        };

        wanted.clamp(*TILES.start(), *TILES.end()) as u32
    }

    /// Records the start time, if no other measurement is on its way.
    pub fn start(&mut self, encoder: &mut wgpu::CommandEncoder) {
        if let Some(q) = self.queries.as_mut().filter(|q| q.pending.is_none()) {
            encoder.write_timestamp(&q.set, 0);
        }
    }

    /// Records the end time of `tiles` tiles.
    pub fn stop(&mut self, encoder: &mut wgpu::CommandEncoder, tiles: u32) {
        if let Some(q) = self.queries.as_mut().filter(|q| q.pending.is_none()) {
            encoder.write_timestamp(&q.set, 1);
            encoder.resolve_query_set(&q.set, 0..2, &q.resolve, 0);
            encoder.copy_buffer_to_buffer(&q.resolve, 0, &q.read, 0, BYTES);
            let ready = Arc::clone(&q.ready);
            encoder.map_buffer_on_submit(&q.read, wgpu::MapMode::Read, .., move |result| {
                // After a device loss the flag stays down, and the budget keeps its value.
                ready.store(result.is_ok(), Ordering::Release);
            });
            q.pending = Some(tiles);
        }
    }
}

impl Pace {
    /// Starts with a small budget.
    fn new() -> Self {
        Self {
            tiles: 4.0,
            rise: 1.1,
            slow: false,
            doubts: 0,
        }
    }

    /// Tiles for this frame. `frame` is the last frame time in seconds.
    ///
    /// shortcut: a GPU that is late even with the least work also counts as a slow screen, and gets a
    /// goal of 22 frames per second. Tell them apart when browsers report the refresh rate.
    fn next(&mut self, frame: f32) -> f32 {
        // If frames are late with the least work, the work is not the cause.
        let doubt = if self.slow {
            frame <= LATE_FRAME
        } else {
            frame > LATE_FRAME && self.tiles <= *TILES.start()
        };
        self.doubts = if doubt { self.doubts + 1 } else { 0 };
        if self.doubts >= PATIENCE {
            *self = Self {
                slow: !self.slow,
                ..Self::new()
            };
        }

        // After a late frame the limit is known, so the budget rises only slowly.
        let limit = if self.slow {
            LATE_SLOW_FRAME
        } else {
            LATE_FRAME
        };
        let late = frame > limit;
        if late {
            self.rise = 1.005;
        }
        let wanted = self.tiles * if late { 0.7 } else { self.rise };
        self.tiles = wanted.clamp(*TILES.start(), *TILES.end());

        self.tiles
    }
}

impl Queries {
    /// The tile count and the milliseconds of a finished measurement.
    #[expect(
        clippy::cast_precision_loss,
        reason = "tile counts and short durations are far below 2^24"
    )]
    fn take(&mut self) -> Option<(f32, f32)> {
        if !self.ready.swap(false, Ordering::Acquire) {
            return None;
        }

        let tiles = self.pending.take()?;
        let range = self.read.get_mapped_range(..).ok()?;
        let [start, end]: [u64; 2] = bytemuck::pod_read_unaligned(&range);
        drop(range);
        self.read.unmap();
        let ticks = end.saturating_sub(start);

        (tiles > 0).then_some((tiles as f32, ticks as f32 * self.period * 1e-6))
    }
}

/// A buffer for two timestamps.
fn buffer(device: &wgpu::Device, usage: wgpu::BufferUsages) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("bake time"),
        size: BYTES,
        usage,
        mapped_at_creation: false,
    })
}

#[cfg(test)]
mod tests {
    use super::Pace;

    /// The budget after `frames` frames on a screen that shows one frame in `refresh` seconds, with a
    /// GPU that needs `cost` seconds for each tile.
    fn settle(pace: &mut Pace, frames: u32, refresh: f32, cost: f32) -> f32 {
        let mut tiles = 4.0;
        for _ in 0..frames {
            let frame = (tiles * cost / refresh).ceil() * refresh;
            tiles = pace.next(frame);
        }

        tiles
    }

    /// A screen with 30 frames per second still gets its picture, and a faster one is found again.
    #[test]
    fn slow_screens_get_work() {
        let mut pace = Pace::new();
        assert!(settle(&mut pace, 300, 1.0 / 30.0, 1e-4) > 100.0);
        assert!(pace.slow);

        settle(&mut pace, 100, 1.0 / 60.0, 1e-7);
        assert!(!pace.slow);
    }

    /// On a normal screen, the work stays near one refresh.
    #[test]
    fn normal_screens_stay_in_time() {
        let mut pace = Pace::new();
        let tiles = settle(&mut pace, 2000, 1.0 / 60.0, 1e-3);

        assert!((8.0..18.0).contains(&tiles), "{tiles}");
        assert!(!pace.slow);
    }
}
