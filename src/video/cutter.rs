use super::{ANALYSIS_HEIGHT, ANALYSIS_WIDTH, FrameCandidate, PageCandidate, VideoError};

const MIN_STABLE_MS: u64 = 200;
const MIN_ALTERNATIVE_SPACING_MS: u64 = 130;
const MAX_FRAMES_PER_PAGE: usize = 3;
const MAX_CANDIDATES: usize = 2_048;
const FINGERPRINT_COLUMNS: usize = 16;
const FINGERPRINT_ROWS: usize = 12;
type Fingerprint = [u8; FINGERPRINT_COLUMNS * FINGERPRINT_ROWS];

#[derive(Default)]
pub(super) struct PageCutter {
    run: Option<StableRun>,
    previous: Option<Appearance>,
    last_timestamp_ms: Option<u64>,
    candidates: Vec<PageCandidate>,
    fingerprints: Vec<Fingerprint>,
}

impl PageCutter {
    pub(super) fn observe(&mut self, timestamp_ms: u64, pixels: Vec<u8>) -> Result<(), VideoError> {
        if self
            .last_timestamp_ms
            .is_some_and(|last| last > timestamp_ms)
        {
            return Err(VideoError::Decode("影片的影格時間順序異常".into()));
        }
        self.last_timestamp_ms = Some(timestamp_ms);
        let appearance = Appearance::from_luma(pixels);
        let Some(paper) = appearance.paper else {
            self.previous = None;
            return self.complete_run();
        };
        if self
            .previous
            .take()
            .is_some_and(|frame| appearance.changed_from(&frame))
        {
            self.complete_run()?;
        }
        let frame = FrameCandidate {
            timestamp_ms,
            source_frame_index: None,
            paper_quad: Some(paper.quad()),
            score: appearance.quality,
        };
        let fingerprint = fingerprint(&appearance.pixels, paper);
        self.run
            .get_or_insert_with(|| StableRun::new(timestamp_ms))
            .retain(frame, fingerprint);
        self.previous = Some(appearance);
        Ok(())
    }

    pub(super) fn completed_count(&self) -> usize {
        self.candidates.len()
    }

    pub(super) fn finish(mut self) -> Result<Vec<PageCandidate>, VideoError> {
        self.complete_run()?;
        Ok(self.candidates)
    }

    fn complete_run(&mut self) -> Result<(), VideoError> {
        let Some(run) = self.run.take() else {
            return Ok(());
        };
        if run.end_ms - run.start_ms < MIN_STABLE_MS {
            return Ok(());
        }
        if self.candidates.len() == MAX_CANDIDATES {
            return Err(VideoError::CandidateLimit);
        }
        let mut frames = run.frames.into_iter();
        let Some((best, fingerprint)) = frames.next() else {
            return Ok(());
        };
        let suspected_duplicate_of = self
            .fingerprints
            .iter()
            .enumerate()
            .filter_map(|(index, other)| {
                fingerprint_distance(&fingerprint, other).map(|distance| (distance, index))
            })
            .min()
            .and_then(|(distance, index)| {
                // This is a visual hint only, including for blanks on the same template.
                (distance <= 5 * fingerprint.len() as u32).then_some(self.candidates[index].id)
            });
        self.fingerprints.push(fingerprint);
        self.candidates.push(PageCandidate {
            id: self.candidates.len() as u64 + 1,
            start_ms: run.start_ms,
            end_ms: run.end_ms,
            best,
            alternatives: frames.map(|(frame, _)| frame).collect(),
            suspected_duplicate_of,
        });
        Ok(())
    }
}

struct StableRun {
    start_ms: u64,
    end_ms: u64,
    frames: Vec<(FrameCandidate, Fingerprint)>,
}

impl StableRun {
    fn new(start_ms: u64) -> Self {
        Self {
            start_ms,
            end_ms: start_ms,
            frames: Vec::with_capacity(MAX_FRAMES_PER_PAGE + 1),
        }
    }

    fn retain(&mut self, frame: FrameCandidate, fingerprint: Fingerprint) {
        self.end_ms = frame.timestamp_ms;
        let near = |other: &FrameCandidate| {
            other.timestamp_ms.abs_diff(frame.timestamp_ms) < MIN_ALTERNATIVE_SPACING_MS
        };
        if self
            .frames
            .iter()
            .any(|(other, _)| near(other) && other.score >= frame.score)
        {
            return;
        }
        self.frames.retain(|(other, _)| !near(other));
        self.frames.push((frame, fingerprint));
        self.frames
            .sort_by(|(left, _), (right, _)| right.score.total_cmp(&left.score));
        self.frames.truncate(MAX_FRAMES_PER_PAGE);
    }
}

struct Appearance {
    pixels: Vec<u8>,
    paper: Option<Region>,
    quality: f32,
}

impl Appearance {
    fn from_luma(pixels: Vec<u8>) -> Self {
        let bright = paper_threshold(&pixels);
        let paper = find_paper(&pixels, bright);
        let quality = paper.map_or(0.0, |paper| measure_quality(&pixels, paper, bright));
        // Backgrounds without detectable marks are left for the manual frame tool.
        let paper = paper.filter(|_| quality >= 0.31);
        Self {
            pixels,
            paper,
            quality,
        }
    }

    fn changed_from(&self, previous: &Self) -> bool {
        let (Some(a), Some(b)) = (self.paper, previous.paper) else {
            return true;
        };
        let Some(region) = a.overlap(b) else {
            return true;
        };
        if region.area() * 5 < a.area().max(b.area()) * 4 {
            return true;
        }
        let region = region.inner();
        let mut sum = 0;
        let mut largest = 0.0_f32;
        for row in 0..6 {
            for column in 0..8 {
                let cell = region.cell(column, row, 8, 6);
                if cell.area() == 0 {
                    continue;
                }
                let difference = cell
                    .indices()
                    .map(|index| u32::from(self.pixels[index].abs_diff(previous.pixels[index])))
                    .sum::<u32>();
                largest = largest.max(difference as f32 / cell.area() as f32);
                sum += difference;
            }
        }
        // A large area catches page-turn motion. A local area can catch a
        // changed number or handwriting even when the printed template repeats.
        sum as f32 / region.area() as f32 > 10.0 || largest > 39.0
    }
}

#[derive(Clone, Copy)]
struct Region {
    left: usize,
    top: usize,
    right: usize,
    bottom: usize,
}

impl Region {
    fn width(self) -> usize {
        self.right - self.left
    }

    fn height(self) -> usize {
        self.bottom - self.top
    }

    fn area(self) -> usize {
        self.width() * self.height()
    }

    fn inner(self) -> Self {
        let dx = self.width() / 12;
        let dy = self.height() / 12;
        Self {
            left: self.left + dx,
            top: self.top + dy,
            right: self.right - dx,
            bottom: self.bottom - dy,
        }
    }

    fn overlap(self, other: Self) -> Option<Self> {
        let left = self.left.max(other.left);
        let right = self.right.min(other.right);
        let top = self.top.max(other.top);
        let bottom = self.bottom.min(other.bottom);
        (left < right && top < bottom).then_some(Self {
            left,
            top,
            right,
            bottom,
        })
    }

    fn cell(self, column: usize, row: usize, columns: usize, rows: usize) -> Self {
        Self {
            left: self.left + self.width() * column / columns,
            right: self.left + self.width() * (column + 1) / columns,
            top: self.top + self.height() * row / rows,
            bottom: self.top + self.height() * (row + 1) / rows,
        }
    }

    fn indices(self) -> impl Iterator<Item = usize> {
        (self.top..self.bottom)
            .flat_map(move |y| (self.left..self.right).map(move |x| y * ANALYSIS_WIDTH + x))
    }

    fn quad(self) -> [[f32; 2]; 4] {
        let left = self.left as f32 / ANALYSIS_WIDTH as f32;
        let right = self.right as f32 / ANALYSIS_WIDTH as f32;
        let top = self.top as f32 / ANALYSIS_HEIGHT as f32;
        let bottom = self.bottom as f32 / ANALYSIS_HEIGHT as f32;
        [[left, top], [right, top], [right, bottom], [left, bottom]]
    }
}

fn paper_threshold(pixels: &[u8]) -> u8 {
    let mut histogram = [0_u32; 256];
    for &value in pixels {
        histogram[usize::from(value)] += 1;
    }
    let target = pixels.len() * 4 / 5;
    let mut count = 0;
    for (value, frequency) in histogram.into_iter().enumerate() {
        count += frequency as usize;
        if count >= target {
            return (value as u8).saturating_sub(32).max(105);
        }
    }
    220
}

fn find_paper(pixels: &[u8], threshold: u8) -> Option<Region> {
    let mut rows = [0_u16; ANALYSIS_HEIGHT];
    let mut cols = [0_u16; ANALYSIS_WIDTH];
    for (y, row) in pixels.chunks_exact(ANALYSIS_WIDTH).enumerate() {
        for (x, &value) in row.iter().enumerate() {
            if value >= threshold {
                rows[y] += 1;
                cols[x] += 1;
            }
        }
    }
    let (left, right) = supported_range(&cols, (ANALYSIS_HEIGHT / 5) as u16)?;
    let (top, bottom) = supported_range(&rows, (ANALYSIS_WIDTH / 5) as u16)?;
    let region = Region {
        left,
        top,
        right,
        bottom,
    };
    (region.width() >= ANALYSIS_WIDTH / 4 && region.height() >= ANALYSIS_HEIGHT / 4)
        .then_some(region)
}

fn supported_range(projection: &[u16], minimum: u16) -> Option<(usize, usize)> {
    let first = projection.iter().position(|&count| count >= minimum)?;
    let last = projection.iter().rposition(|&count| count >= minimum)?;
    Some((first, last + 1))
}

fn measure_quality(pixels: &[u8], paper: Region, bright: u8) -> f32 {
    let interior = paper.inner();
    let mut gradients = 0;
    for index in interior.indices() {
        let horizontal = pixels[index].abs_diff(pixels[index - 1]);
        let vertical = pixels[index].abs_diff(pixels[index - ANALYSIS_WIDTH]);
        gradients += u32::from(horizontal) + u32::from(vertical);
    }
    let sharpness = (gradients as f32 / (interior.area() as f32 * 21.0)).min(1.0);
    // The work surface can be light too. Require ink or print edges in the core.
    if sharpness < 0.025 {
        return 0.0;
    }
    let coverage = (paper.area() as f32 / (pixels.len() as f32 * 0.62)).min(1.0);
    let header = interior.cell(1, 0, 2, 4);
    let totals = interior.cell(1, 3, 2, 4);
    let bright_count = header
        .indices()
        .chain(totals.indices())
        .filter(|&index| pixels[index] >= bright)
        .count();
    let unobstructed =
        (bright_count as f32 / ((header.area() + totals.area()) as f32 * 0.84)).min(1.0);
    let mut lightest = 0.0_f32;
    let mut darkest = 255.0_f32;
    for row in 0..3 {
        for column in 0..3 {
            let cell = interior.cell(column, row, 3, 3);
            let average = cell.indices().map(|i| u32::from(pixels[i])).sum::<u32>() as f32
                / cell.area() as f32;
            lightest = lightest.max(average);
            darkest = darkest.min(average);
        }
    }
    let even_light = (1.0 - (lightest - darkest) / 150.0).max(0.0);
    0.35 * sharpness + 0.25 * unobstructed + 0.25 * coverage + 0.15 * even_light
}

fn fingerprint(pixels: &[u8], paper: Region) -> Fingerprint {
    let interior = paper.inner();
    let mut fingerprint = [0; FINGERPRINT_COLUMNS * FINGERPRINT_ROWS];
    for (index, value) in fingerprint.iter_mut().enumerate() {
        let cell = interior.cell(
            index % FINGERPRINT_COLUMNS,
            index / FINGERPRINT_COLUMNS,
            FINGERPRINT_COLUMNS,
            FINGERPRINT_ROWS,
        );
        let sum = cell.indices().map(|i| u32::from(pixels[i])).sum::<u32>();
        *value = (sum / cell.area() as u32) as u8;
    }
    fingerprint
}

fn fingerprint_distance(a: &Fingerprint, b: &Fingerprint) -> Option<u32> {
    let mut distance = 0;
    for (&left, &right) in a.iter().zip(b) {
        let difference = left.abs_diff(right);
        // A matching form layout can hide a serial-number patch that changed.
        if difference > 28 {
            return None;
        }
        distance += u32::from(difference);
    }
    Some(distance)
}
