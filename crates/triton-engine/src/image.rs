#![forbid(unsafe_code)]

//! Safe CPU-side image and texture management for `triton-engine`.
//!
//! Tracks image metadata (`ImageId` -> dimensions) and queues pending GPU
//! uploads/updates/deletions so `ui/` can reference wallpaper crossfades,
//! album art, user avatars, and live screencopy window previews without ever
//! touching OpenGL.

use std::collections::{HashMap, HashSet};
use std::os::fd::OwnedFd;

use sha2::{Digest as _, Sha256};

/// Sentinel DRM format modifier (`DRM_FORMAT_MOD_INVALID`) indicating that no
/// explicit modifier should be passed to `EGL_EXT_image_dma_buf_import_modifiers`.
pub const DRM_FORMAT_MOD_INVALID: u64 = 0x00ff_ffff_ffff_ffff;

/// One DMA-BUF memory plane for [`DmaBufData`].
#[derive(Debug)]
pub struct DmaBufPlane {
    /// Linux DMA-BUF file descriptor (e.g. from QEMU `ScanoutDMABUF` / `ScanoutDMABUF2`).
    pub fd: OwnedFd,
    /// Byte offset to the start of this plane inside `fd`.
    pub offset: u32,
    /// Row stride (pitch) in bytes for this plane.
    pub stride: u32,
}

/// Zero-copy external DMA-BUF texture payload imported via
/// `EGL_EXT_image_dma_buf_import` → `GL_TEXTURE_2D`.
#[derive(Debug)]
pub struct DmaBufData {
    /// Backing buffer width in pixels (always `> 0`).
    pub width: u32,
    /// Backing buffer height in pixels (always `> 0`).
    pub height: u32,
    /// Optional visible sub-rectangle `[x, y, w, h]` within the backing buffer
    /// (for multi-plane `ScanoutDMABUF2` crop regions).
    pub crop: Option<[u32; 4]>,
    /// DRM fourcc pixel format code (e.g. `DRM_FORMAT_XRGB8888`, `DRM_FORMAT_ARGB8888`).
    pub fourcc: u32,
    /// DRM format modifier (use [`DRM_FORMAT_MOD_INVALID`] when implicit/unspecified).
    pub modifier: u64,
    /// Whether row 0 is at the top of the image (`false` flips V during sampling).
    pub y0_top: bool,
    /// Between 1 and 4 DMA-BUF planes.
    pub planes: Vec<DmaBufPlane>,
}

impl DmaBufData {
    /// Validate and construct a multi-plane [`DmaBufData`].
    ///
    /// Returns `None` if dimensions are zero, `planes` is empty or exceeds 4,
    /// or any plane has a zero stride.
    pub fn new(
        width: u32,
        height: u32,
        fourcc: u32,
        modifier: u64,
        y0_top: bool,
        planes: Vec<DmaBufPlane>,
    ) -> Option<Self> {
        if width == 0 || height == 0 || planes.is_empty() || planes.len() > 4 {
            return None;
        }
        if planes.iter().any(|p| p.stride == 0) {
            return None;
        }
        Some(Self {
            width,
            height,
            crop: None,
            fourcc,
            modifier,
            y0_top,
            planes,
        })
    }

    /// Attach a validated visible crop rectangle `[x, y, w, h]` within the
    /// backing `(width, height)` buffer.
    #[must_use]
    pub fn with_crop(mut self, x: u32, y: u32, w: u32, h: u32) -> Self {
        if w > 0
            && h > 0
            && x.saturating_add(w) <= self.width
            && y.saturating_add(h) <= self.height
            && (x != 0 || y != 0 || w != self.width || h != self.height)
        {
            self.crop = Some([x, y, w, h]);
        }
        self
    }

    /// Visible `(width, height)` of this DMA-BUF after applying any crop.
    #[must_use]
    pub fn visible_dimensions(&self) -> (u32, u32) {
        self.crop
            .map_or((self.width, self.height), |[_, _, w, h]| (w, h))
    }

    /// Normalized `[u0, v0, uw, vh]` crop rectangle in `0.0..=1.0`, if cropped.
    #[must_use]
    pub fn normalized_crop(&self) -> Option<[f32; 4]> {
        let [x, y, w, h] = self.crop?;
        let bw = self.width as f32;
        let bh = self.height as f32;
        Some([x as f32 / bw, y as f32 / bh, w as f32 / bw, h as f32 / bh])
    }

    /// Convenience constructor for a single-plane DMA-BUF (such as QEMU `ScanoutDMABUF`).
    pub fn single_plane(
        width: u32,
        height: u32,
        fourcc: u32,
        modifier: u64,
        y0_top: bool,
        plane: DmaBufPlane,
    ) -> Option<Self> {
        Self::new(width, height, fourcc, modifier, y0_top, vec![plane])
    }
}

/// Opaque handle to a managed image/texture in [`ImageStore`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ImageId(pub u64);

/// How an image is fitted into its destination rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ImageFit {
    /// Scale uniformly to fill the destination, center-cropping overflow.
    #[default]
    Cover,
    /// Scale uniformly to fit inside the destination, letterboxing if needed.
    Contain,
    /// Stretch to fill the destination without preserving aspect ratio.
    Fill,
}

/// Visual presentation parameters for rendering an image.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ImageStyle {
    /// Aspect-ratio fitting mode.
    pub fit: ImageFit,
    /// Opacity multiplier in `0.0..=1.0`.
    pub opacity: f32,
    /// Normalized blur strength in `0.0..=1.0` (e.g. private previews / lock backdrop).
    pub blur: f32,
    /// Desaturation amount in `0.0..=1.0`.
    pub desaturate: f32,
    /// Optional second image for wallpaper crossfade.
    pub crossfade_to: Option<ImageId>,
    /// Crossfade blend factor in `0.0..=1.0`.
    pub crossfade_t: f32,
}

impl Default for ImageStyle {
    fn default() -> Self {
        Self {
            fit: ImageFit::default(),
            opacity: 1.0,
            blur: 0.0,
            desaturate: 0.0,
            crossfade_to: None,
            crossfade_t: 0.0,
        }
    }
}

/// Validated RGBA8 pixel buffer ready for GPU upload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageData {
    /// Image width in pixels (always `> 0` when constructed via [`ImageData::from_rgba`]).
    pub width: u32,
    /// Image height in pixels (always `> 0` when constructed via [`ImageData::from_rgba`]).
    pub height: u32,
    /// Straight or premultiplied RGBA8 pixels (`width * height * 4` bytes).
    pub rgba: Vec<u8>,
}

impl ImageData {
    /// Construct [`ImageData`] after validating non-zero dimensions and exact byte length.
    pub fn from_rgba(width: u32, height: u32, rgba: Vec<u8>) -> Option<Self> {
        if width == 0 || height == 0 {
            return None;
        }
        let expected_len = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        if rgba.len() != expected_len {
            return None;
        }
        Some(Self {
            width,
            height,
            rgba,
        })
    }
}

/// Default VRAM byte budget for content-addressed cached textures (64 MiB).
const DEFAULT_CACHE_BUDGET_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, Copy)]
struct CacheEntry {
    id: ImageId,
    bytes: usize,
    last_used: u64,
}

/// CPU-side image registry and GPU upload/deletion queue.
#[derive(Debug)]
pub struct ImageStore {
    next_id: u64,
    dimensions: HashMap<ImageId, (u32, u32)>,
    /// Which pixels each image holds: bumped by every insert and update, so
    /// a draw of the same id with new pixels damages where it is drawn.
    revisions: HashMap<ImageId, u64>,
    next_revision: u64,
    pending_uploads: Vec<(ImageId, ImageData)>,
    pending_dmabufs: Vec<(ImageId, DmaBufData)>,
    pending_deletions: Vec<ImageId>,
    /// Images whose GPU texture has row 0 at the bottom (`y0_top == false`) and
    /// therefore need vertical UV inversion when painted.
    y_flipped: HashSet<ImageId>,
    /// Optional normalized `[u0, v0, uw, vh]` crop region within a larger backing texture.
    crops: HashMap<ImageId, [f32; 4]>,
    /// SHA-256 content digest -> cached texture entry for deduplication & LRU eviction.
    cache_by_hash: HashMap<[u8; 32], CacheEntry>,
    /// Reverse index (`ImageId` -> content digest) for O(1) `touch`, `update`, and `remove`.
    hash_by_id: HashMap<ImageId, [u8; 32]>,
    cache_bytes: usize,
    cache_budget_bytes: usize,
    cache_tick: u64,
}

impl Default for ImageStore {
    fn default() -> Self {
        Self::new()
    }
}

impl ImageStore {
    /// Create an empty image store.
    pub fn new() -> Self {
        Self {
            next_id: 1,
            dimensions: HashMap::new(),
            revisions: HashMap::new(),
            next_revision: 1,
            pending_uploads: Vec::new(),
            pending_dmabufs: Vec::new(),
            pending_deletions: Vec::new(),
            y_flipped: HashSet::new(),
            crops: HashMap::new(),
            cache_by_hash: HashMap::new(),
            hash_by_id: HashMap::new(),
            cache_bytes: 0,
            cache_budget_bytes: DEFAULT_CACHE_BUDGET_BYTES,
            cache_tick: 0,
        }
    }

    /// Set the maximum RGBA byte budget for content-addressed cached textures
    /// inserted via [`Self::insert_cached`], evicting least-recently-used entries
    /// immediately if the cache is over budget.
    pub fn set_cache_budget(&mut self, bytes: usize) {
        self.cache_budget_bytes = bytes;
        self.evict_over_budget(None);
    }

    /// Current total RGBA bytes held by content-addressed cached textures.
    #[must_use]
    pub fn cache_bytes(&self) -> usize {
        self.cache_bytes
    }

    /// Number of content-addressed cached textures currently resident.
    #[must_use]
    pub fn cached_count(&self) -> usize {
        self.cache_by_hash.len()
    }

    /// Insert (or reuse) a texture addressed by its SHA-256 content digest.
    ///
    /// Identical `(width, height, rgba)` payloads return the existing [`ImageId`]
    /// without queuing another GPU upload. When the cache exceeds its byte
    /// budget (default 64 MiB, see [`Self::set_cache_budget`]), the least
    /// recently used cached textures are evicted and queued for GPU deletion.
    ///
    /// If a single image is larger than the configured budget (including when
    /// the budget is `0`), it is inserted as an uncached image so the strict
    /// `cache_bytes() <= budget` invariant always holds. Manually inserted
    /// textures from [`Self::insert`] are never evicted.
    pub fn insert_cached(&mut self, data: ImageData) -> ImageId {
        let bytes = data.rgba.len();
        if bytes > self.cache_budget_bytes {
            return self.insert(data);
        }

        let hash = content_hash(data.width, data.height, &data.rgba);
        self.cache_tick = self.cache_tick.wrapping_add(1);
        let tick = self.cache_tick;

        if let Some(entry) = self.cache_by_hash.get_mut(&hash) {
            entry.last_used = tick;
            return entry.id;
        }

        let id = self.insert(data);
        self.cache_by_hash.insert(
            hash,
            CacheEntry {
                id,
                bytes,
                last_used: tick,
            },
        );
        self.hash_by_id.insert(id, hash);
        self.cache_bytes = self.cache_bytes.saturating_add(bytes);
        self.evict_over_budget(Some(id));
        id
    }

    /// Mark a content-addressed cached texture as recently used so it stays hot
    /// in the LRU cache. No-op for unknown or non-cached IDs.
    pub fn touch_cached(&mut self, id: ImageId) {
        if let Some(&hash) = self.hash_by_id.get(&id)
            && let Some(entry) = self.cache_by_hash.get_mut(&hash)
        {
            self.cache_tick = self.cache_tick.wrapping_add(1);
            entry.last_used = self.cache_tick;
        }
    }

    fn evict_over_budget(&mut self, protect: Option<ImageId>) {
        while self.cache_bytes > self.cache_budget_bytes {
            let victim = self
                .cache_by_hash
                .iter()
                .filter(|(_, e)| Some(e.id) != protect)
                .min_by_key(|(_, e)| e.last_used)
                .map(|(&hash, e)| (hash, e.id));
            let Some((_, victim_id)) = victim else {
                break;
            };
            self.remove(victim_id);
        }
    }

    /// Insert a new external DMA-BUF image, allocating a fresh [`ImageId`] and
    /// queuing zero-copy EGL import into a `GL_TEXTURE_2D`.
    pub fn insert_dmabuf(&mut self, data: DmaBufData) -> ImageId {
        let id = ImageId(self.next_id);
        self.next_id = self.next_id.wrapping_add(1).max(1);
        self.dimensions.insert(id, data.visible_dimensions());
        // In Triton's UI shader, `v = 0` maps to the top of the screen quad.
        // Matching QEMU's `gtk-gl-area.c` convention (`y0_top == false` maps
        // texture `v = 0` to the top of the screen; `y0_top == true` requires
        // flipping V), we invert V iff `data.y0_top` is true.
        if data.y0_top {
            self.y_flipped.insert(id);
        } else {
            self.y_flipped.remove(&id);
        }
        if let Some(crop) = data.normalized_crop() {
            self.crops.insert(id, crop);
        } else {
            self.crops.remove(&id);
        }
        self.bump(id);
        self.pending_dmabufs.push((id, data));
        id
    }

    /// Replace an existing image with a new zero-copy DMA-BUF without reallocating
    /// its [`ImageId`]. Returns `false` if `id` is unknown.
    pub fn update_dmabuf(&mut self, id: ImageId, data: DmaBufData) -> bool {
        let Some(dims) = self.dimensions.get_mut(&id) else {
            return false;
        };
        if let Some(hash) = self.hash_by_id.remove(&id)
            && let Some(entry) = self.cache_by_hash.remove(&hash)
        {
            self.cache_bytes = self.cache_bytes.saturating_sub(entry.bytes);
        }
        *dims = data.visible_dimensions();
        // In Triton's UI shader, `v = 0` maps to the top of the screen quad.
        // Matching QEMU's `gtk-gl-area.c` convention (`y0_top == false` maps
        // texture `v = 0` to the top of the screen; `y0_top == true` requires
        // flipping V), we invert V iff `data.y0_top` is true.
        if data.y0_top {
            self.y_flipped.insert(id);
        } else {
            self.y_flipped.remove(&id);
        }
        if let Some(crop) = data.normalized_crop() {
            self.crops.insert(id, crop);
        } else {
            self.crops.remove(&id);
        }
        self.bump(id);
        self.pending_uploads
            .retain(|(queued_id, _)| *queued_id != id);
        if let Some((_, queued)) = self
            .pending_dmabufs
            .iter_mut()
            .find(|(queued_id, _)| *queued_id == id)
        {
            *queued = data;
        } else {
            self.pending_dmabufs.push((id, data));
        }
        true
    }

    /// Mark an already-imported external texture (e.g. a live DMA-BUF updated
    /// in place by QEMU `UpdateDMABUF`) as having new contents so the next
    /// frame's damage diff repaints any element displaying `id`.
    ///
    /// Returns `false` if `id` is unknown.
    pub fn mark_updated(&mut self, id: ImageId) -> bool {
        if !self.dimensions.contains_key(&id) {
            return false;
        }
        self.bump(id);
        true
    }

    /// Whether `id` stores row 0 at the bottom (`y0_top == false`) and needs
    /// vertical UV inversion during painting.
    #[must_use]
    pub fn is_y_flipped(&self, id: ImageId) -> bool {
        self.y_flipped.contains(&id)
    }

    /// Normalized `[u0, v0, uw, vh]` crop region for `id`, if it displays a
    /// sub-rectangle of a larger backing texture.
    #[must_use]
    pub fn crop_uv(&self, id: ImageId) -> Option<[f32; 4]> {
        self.crops.get(&id).copied()
    }

    /// Insert a new image, allocating a fresh [`ImageId`] and queuing a GPU upload.
    pub fn insert(&mut self, data: ImageData) -> ImageId {
        let id = ImageId(self.next_id);
        self.next_id = self.next_id.wrapping_add(1).max(1);
        self.dimensions.insert(id, (data.width, data.height));
        self.bump(id);
        self.pending_uploads.push((id, data));
        id
    }

    fn bump(&mut self, id: ImageId) {
        self.revisions.insert(id, self.next_revision);
        self.next_revision += 1;
    }

    /// Which pixels `id` holds now (0 for an unknown id): changes with every
    /// [`Self::update`].
    pub fn revision(&self, id: ImageId) -> u64 {
        self.revisions.get(&id).copied().unwrap_or(0)
    }

    /// Replace pixel data for an existing image without reallocating its [`ImageId`].
    ///
    /// Intended for live screencopy frames. If `id` was previously tracked in
    /// the content-addressed cache, it is detached from the cache first so
    /// subsequent [`Self::insert_cached`] calls for the original pixels never
    /// alias the mutated texture. Returns `false` if `id` is unknown.
    pub fn update(&mut self, id: ImageId, data: ImageData) -> bool {
        let Some(dims) = self.dimensions.get_mut(&id) else {
            return false;
        };
        if let Some(hash) = self.hash_by_id.remove(&id)
            && let Some(entry) = self.cache_by_hash.remove(&hash)
        {
            self.cache_bytes = self.cache_bytes.saturating_sub(entry.bytes);
        }
        *dims = (data.width, data.height);
        self.y_flipped.remove(&id);
        self.crops.remove(&id);
        self.pending_dmabufs
            .retain(|(queued_id, _)| *queued_id != id);
        self.bump(id);
        if let Some((_, queued)) = self
            .pending_uploads
            .iter_mut()
            .find(|(queued_id, _)| *queued_id == id)
        {
            *queued = data;
        } else {
            self.pending_uploads.push((id, data));
        }
        true
    }

    /// Remove an image and queue its GPU texture for deletion.
    ///
    /// Returns `false` if `id` is unknown.
    pub fn remove(&mut self, id: ImageId) -> bool {
        if self.dimensions.remove(&id).is_none() {
            return false;
        }
        if let Some(hash) = self.hash_by_id.remove(&id)
            && let Some(entry) = self.cache_by_hash.remove(&hash)
        {
            self.cache_bytes = self.cache_bytes.saturating_sub(entry.bytes);
        }
        self.revisions.remove(&id);
        self.y_flipped.remove(&id);
        self.crops.remove(&id);
        self.pending_uploads
            .retain(|(queued_id, _)| *queued_id != id);
        self.pending_dmabufs
            .retain(|(queued_id, _)| *queued_id != id);
        self.pending_deletions.push(id);
        true
    }

    /// Query the pixel dimensions `(width, height)` of a stored image.
    pub fn dimensions(&self, id: ImageId) -> Option<(u32, u32)> {
        self.dimensions.get(&id).copied()
    }

    /// Returns `true` if any texture uploads, DMA-BUF imports, or deletions are waiting for GPU sync.
    #[must_use]
    pub fn has_pending_changes(&self) -> bool {
        !self.pending_uploads.is_empty()
            || !self.pending_dmabufs.is_empty()
            || !self.pending_deletions.is_empty()
    }

    /// Returns `true` if removed images still hold GPU textures to delete.
    #[must_use]
    pub fn has_pending_removals(&self) -> bool {
        !self.pending_deletions.is_empty()
    }

    /// Drain all queued GPU texture uploads/re-uploads.
    pub fn drain_uploads(&mut self) -> Vec<(ImageId, ImageData)> {
        std::mem::take(&mut self.pending_uploads)
    }

    /// Drain all queued external DMA-BUF imports.
    pub fn drain_dmabufs(&mut self) -> Vec<(ImageId, DmaBufData)> {
        std::mem::take(&mut self.pending_dmabufs)
    }

    /// Drain all queued GPU texture deletions.
    pub fn drain_deletions(&mut self) -> Vec<ImageId> {
        std::mem::take(&mut self.pending_deletions)
    }
}

/// SHA-256 content digest for collision-free deduplication of thumbnails and icons.
fn content_hash(width: u32, height: u32, rgba: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(width.to_le_bytes());
    hasher.update(height.to_le_bytes());
    hasher.update(rgba);
    hasher.finalize().into()
}

/// Compute normalized `[u0, v0, uw, vh]` texture coordinates in `0.0..=1.0`.
///
/// - [`ImageFit::Cover`]: center-crops the source to match the destination aspect ratio.
/// - [`ImageFit::Contain`]: returns `[0.0, 0.0, 1.0, 1.0]`; pair with [`compute_contain_dst`]
///   for the letterboxed destination rectangle.
/// - [`ImageFit::Fill`]: returns `[0.0, 0.0, 1.0, 1.0]`.
pub fn compute_uv_rect(src_w: f32, src_h: f32, dst_w: f32, dst_h: f32, fit: ImageFit) -> [f32; 4] {
    match fit {
        ImageFit::Contain | ImageFit::Fill => [0.0, 0.0, 1.0, 1.0],
        ImageFit::Cover => {
            if src_w <= 0.0 || src_h <= 0.0 || dst_w <= 0.0 || dst_h <= 0.0 {
                return [0.0, 0.0, 1.0, 1.0];
            }
            let src_aspect = src_w / src_h;
            let dst_aspect = dst_w / dst_h;
            if src_aspect > dst_aspect {
                let uw = dst_aspect / src_aspect;
                let u0 = (1.0 - uw) * 0.5;
                [u0, 0.0, uw, 1.0]
            } else {
                let vh = src_aspect / dst_aspect;
                let v0 = (1.0 - vh) * 0.5;
                [0.0, v0, 1.0, vh]
            }
        }
    }
}

/// Compute the letterboxed destination rectangle `[x, y, w, h]` for [`ImageFit::Contain`].
pub fn compute_contain_dst(src_w: f32, src_h: f32, dst: [f32; 4]) -> [f32; 4] {
    let [dx, dy, dw, dh] = dst;
    if src_w <= 0.0 || src_h <= 0.0 || dw <= 0.0 || dh <= 0.0 {
        return dst;
    }
    let src_aspect = src_w / src_h;
    let dst_aspect = dw / dh;
    if src_aspect > dst_aspect {
        let h = dw / src_aspect;
        let y = dy + (dh - h) * 0.5;
        [dx, y, dw, h]
    } else {
        let w = dh * src_aspect;
        let x = dx + (dw - w) * 0.5;
        [x, dy, w, dh]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx_eq(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    fn approx_rect(a: [f32; 4], b: [f32; 4]) -> bool {
        a.iter().zip(b.iter()).all(|(&x, &y)| approx_eq(x, y))
    }

    #[test]
    fn from_rgba_validates_dimensions_and_length() {
        assert!(ImageData::from_rgba(0, 4, vec![]).is_none());
        assert!(ImageData::from_rgba(4, 0, vec![]).is_none());
        assert!(ImageData::from_rgba(2, 2, vec![0; 15]).is_none());
        assert!(ImageData::from_rgba(2, 2, vec![0; 17]).is_none());

        let valid = ImageData::from_rgba(2, 3, vec![255; 2 * 3 * 4]).unwrap();
        assert_eq!(valid.width, 2);
        assert_eq!(valid.height, 3);
        assert_eq!(valid.rgba.len(), 24);
    }

    #[test]
    fn store_insert_update_remove_and_drain() {
        let mut store = ImageStore::new();
        let frame1 = ImageData::from_rgba(4, 4, vec![1; 64]).unwrap();
        let id = store.insert(frame1);
        assert_eq!(store.dimensions(id), Some((4, 4)));

        let uploads = store.drain_uploads();
        assert_eq!(uploads.len(), 1);
        assert_eq!(uploads[0].0, id);
        assert_eq!(uploads[0].1.rgba[0], 1);
        assert_eq!(store.drain_uploads().len(), 0);

        // Live screencopy re-upload without reallocating ImageId.
        let frame2 = ImageData::from_rgba(8, 6, vec![2; 8 * 6 * 4]).unwrap();
        assert!(store.update(id, frame2));
        assert_eq!(store.dimensions(id), Some((8, 6)));

        // Coalesced second update before GPU drains.
        let frame3 = ImageData::from_rgba(8, 6, vec![3; 8 * 6 * 4]).unwrap();
        assert!(store.update(id, frame3));

        let uploads = store.drain_uploads();
        assert_eq!(uploads.len(), 1);
        assert_eq!(uploads[0].0, id);
        assert_eq!(uploads[0].1.rgba[0], 3);

        // Updating an unknown id returns false.
        let bogus = ImageId(999);
        let dummy = ImageData::from_rgba(1, 1, vec![0; 4]).unwrap();
        assert!(!store.update(bogus, dummy));
        assert_eq!(store.drain_uploads().len(), 0);

        // Remove queues deletion and clears metadata.
        assert!(store.remove(id));
        assert!(!store.remove(id));
        assert_eq!(store.dimensions(id), None);

        let deletions = store.drain_deletions();
        assert_eq!(deletions, vec![id]);
        assert_eq!(store.drain_deletions().len(), 0);
    }

    #[test]
    fn pending_removals_drain_on_their_own() {
        let mut store = ImageStore::new();
        let id = store.insert(ImageData::from_rgba(1, 1, vec![0; 4]).unwrap());
        assert!(!store.has_pending_removals(), "an insert is an upload");
        assert!(store.remove(id));
        assert!(store.has_pending_removals());
        assert_eq!(store.drain_deletions(), vec![id]);
        assert!(!store.has_pending_removals());
        assert!(!store.has_pending_changes());

        // Draining removals leaves other images' uploads queued.
        let kept = store.insert(ImageData::from_rgba(1, 1, vec![0; 4]).unwrap());
        let gone = store.insert(ImageData::from_rgba(1, 1, vec![0; 4]).unwrap());
        store.remove(gone);
        assert_eq!(store.drain_deletions(), vec![gone]);
        assert!(store.has_pending_changes());
        let uploads = store.drain_uploads();
        assert_eq!(uploads.len(), 1);
        assert_eq!(uploads[0].0, kept);
    }

    #[test]
    fn compute_uv_rect_cover_and_fill() {
        // Wide 200x100 image into 100x100 square: crop left/right 25%.
        let uv_wide = compute_uv_rect(200.0, 100.0, 100.0, 100.0, ImageFit::Cover);
        assert!(approx_rect(uv_wide, [0.25, 0.0, 0.5, 1.0]));

        // Tall 100x200 image into 200x100 wide dst: src_aspect=0.5, dst_aspect=2.0 -> vh=0.25.
        let uv_tall = compute_uv_rect(100.0, 200.0, 200.0, 100.0, ImageFit::Cover);
        assert!(approx_rect(uv_tall, [0.0, 0.375, 1.0, 0.25]));

        // Fill always uses full texture UVs.
        let uv_fill = compute_uv_rect(200.0, 100.0, 100.0, 300.0, ImageFit::Fill);
        assert!(approx_rect(uv_fill, [0.0, 0.0, 1.0, 1.0]));

        // Contain returns full UVs; destination letterboxing is handled by compute_contain_dst.
        let uv_contain = compute_uv_rect(200.0, 100.0, 100.0, 100.0, ImageFit::Contain);
        assert!(approx_rect(uv_contain, [0.0, 0.0, 1.0, 1.0]));
    }

    #[test]
    fn compute_contain_dst_letterboxes_correctly() {
        // Wide 200x100 into [10, 20, 100, 100] -> width-bound: 100x50 centered vertically.
        let dst_wide = compute_contain_dst(200.0, 100.0, [10.0, 20.0, 100.0, 100.0]);
        assert!(approx_rect(dst_wide, [10.0, 45.0, 100.0, 50.0]));

        // Tall 100x200 into [10, 20, 200, 100] -> height-bound: 50x100 centered horizontally.
        let dst_tall = compute_contain_dst(100.0, 200.0, [10.0, 20.0, 200.0, 100.0]);
        assert!(approx_rect(dst_tall, [85.0, 20.0, 50.0, 100.0]));
    }

    #[test]
    fn content_addressed_cache_deduplicates_and_evicts_lru() {
        let mut store = ImageStore::new();
        // Budget fits two 2x2 RGBA images (16 bytes each = 32 bytes).
        store.set_cache_budget(32);

        let a1 = store.insert_cached(ImageData::from_rgba(2, 2, vec![1; 16]).unwrap());
        let a2 = store.insert_cached(ImageData::from_rgba(2, 2, vec![1; 16]).unwrap());
        assert_eq!(a1, a2, "identical pixels reuse the same ImageId");
        assert_eq!(store.drain_uploads().len(), 1, "no duplicate GPU upload");

        let b = store.insert_cached(ImageData::from_rgba(2, 2, vec![2; 16]).unwrap());
        assert_eq!(store.cached_count(), 2);
        assert_eq!(store.cache_bytes(), 32);

        // Touch `a1` so `b` becomes the least recently used entry.
        store.touch_cached(a1);
        let c = store.insert_cached(ImageData::from_rgba(2, 2, vec![3; 16]).unwrap());

        assert_eq!(store.cached_count(), 2);
        assert_eq!(store.cache_bytes(), 32);
        assert!(store.dimensions(a1).is_some());
        assert!(store.dimensions(c).is_some());
        assert!(store.dimensions(b).is_none(), "LRU entry `b` was evicted");
        assert_eq!(store.drain_deletions(), vec![b]);
    }

    #[test]
    fn updating_cached_image_detaches_it_and_oversized_bypasses_budget() {
        let mut store = ImageStore::new();
        let orig = ImageData::from_rgba(2, 2, vec![7; 16]).unwrap();
        let id = store.insert_cached(orig.clone());
        assert_eq!(store.cached_count(), 1);
        assert_eq!(store.cache_bytes(), 16);

        // Mutating `id` invalidates its content-addressed cache entry.
        assert!(store.update(id, ImageData::from_rgba(1, 1, vec![9; 4]).unwrap()));
        assert_eq!(store.cached_count(), 0);
        assert_eq!(store.cache_bytes(), 0);

        // Reinserting the original pixels allocates a fresh ID instead of aliasing mutated `id`.
        let id2 = store.insert_cached(orig);
        assert_ne!(id, id2);
        assert_eq!(store.dimensions(id), Some((1, 1)));
        assert_eq!(store.dimensions(id2), Some((2, 2)));

        // Zero budget never retains cached entries.
        store.set_cache_budget(0);
        assert_eq!(store.cached_count(), 0);
        assert_eq!(store.cache_bytes(), 0);
        let uncached = store.insert_cached(ImageData::from_rgba(1, 1, vec![5; 4]).unwrap());
        assert!(store.dimensions(uncached).is_some());
        assert_eq!(store.cached_count(), 0);
        assert_eq!(store.cache_bytes(), 0);
    }

    #[test]
    fn dmabuf_store_insert_update_coalesce_yflip_and_mark_updated() {
        use std::fs::File;

        let dummy_fd = || -> OwnedFd { File::open("/dev/null").expect("open /dev/null").into() };

        // Invalid dimensions, empty planes, or zero stride are rejected.
        assert!(DmaBufData::new(0, 10, 0x34325258, DRM_FORMAT_MOD_INVALID, true, vec![]).is_none());
        assert!(
            DmaBufData::single_plane(
                1280,
                720,
                0x34325258,
                0,
                true,
                DmaBufPlane {
                    fd: dummy_fd(),
                    offset: 0,
                    stride: 0,
                },
            )
            .is_none()
        );

        let mut store = ImageStore::new();
        let buf1 = DmaBufData::single_plane(
            1280,
            720,
            0x34325258,
            DRM_FORMAT_MOD_INVALID,
            false,
            DmaBufPlane {
                fd: dummy_fd(),
                offset: 0,
                stride: 1280 * 4,
            },
        )
        .unwrap();
        let id = store.insert_dmabuf(buf1);
        assert_eq!(store.dimensions(id), Some((1280, 720)));
        assert!(!store.is_y_flipped(id));
        assert!(store.has_pending_changes());
        let rev1 = store.revision(id);

        // Coalesced second DMA-BUF update before drain replaces pending payload and updates y_flipped.
        let buf2 = DmaBufData::single_plane(
            1920,
            1080,
            0x34325258,
            0,
            true,
            DmaBufPlane {
                fd: dummy_fd(),
                offset: 0,
                stride: 1920 * 4,
            },
        )
        .unwrap();
        assert!(store.update_dmabuf(id, buf2));
        assert_eq!(store.dimensions(id), Some((1920, 1080)));
        assert!(store.is_y_flipped(id));
        assert!(store.revision(id) > rev1);

        let drained = store.drain_dmabufs();
        assert_eq!(drained.len(), 1);
        assert_eq!(drained[0].0, id);
        assert_eq!(drained[0].1.width, 1920);
        assert!(!store.has_pending_changes());

        // In-place DMA-BUF damage (`UpdateDMABUF`) bumps revision without re-queuing import.
        let rev2 = store.revision(id);
        assert!(store.mark_updated(id));
        assert!(store.revision(id) > rev2);
        assert!(!store.has_pending_changes());

        assert!(store.remove(id));
        assert!(!store.is_y_flipped(id));
        assert_eq!(store.drain_deletions(), vec![id]);
    }
}
