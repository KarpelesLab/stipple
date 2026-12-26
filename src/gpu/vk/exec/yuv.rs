//! YUV pictures in memory ([`YuvImage`]) on Vulkan: a sampled image per
//! plane (`R8`, and `R8G8` for NV12's interleaved chroma; `R16_SFLOAT` and
//! `R16G16_SFLOAT` holding a 10-bit picture's codes, formats every device
//! samples and filters), kept by the picture's identity, each copied into
//! again from a staging buffer of its own when its plane's version moves
//! (only that plane), and sampled by `quad_yuv.frag` with the picture's
//! matrix (and its tone mapping, for PQ and HLG).

use super::*;
use crate::platform::external::{HALF_CODE_SCALE, YuvConvert};
use crate::render::YuvImage;

/// A YUV picture's images, one a plane, each holding its plane as of
/// `versions`.
pub(super) struct YuvTex {
    image: Weak<YuvImage>,
    planes: Vec<Image>,
    versions: Vec<u64>,
    /// Half floats (10-bit samples' codes), else 8-bit.
    half: bool,
    used: u64,
    pub(super) bytes: usize,
}

/// What a frame's YUV picture is drawn from.
#[derive(Clone, Copy, Debug)]
pub(super) enum YuvView {
    /// Its planes' views: the luma, the chroma (Cb and Cr, or Cb), and Cr
    /// where it's a plane of its own (else the chroma again); and how to
    /// convert them.
    Planes([VkImageView; 3], YuvConvert),
    /// Nothing (past the size limit, as an image that big is left out).
    Nothing,
}

impl VkExecutor {
    /// Bring the planes of each YUV picture the frame draws up to date: the
    /// images made the first time, then a copy into each whose plane's
    /// version moved, recorded after the frame's other uploads. The view
    /// each picture is drawn from, in `rec.yuvs`' order.
    pub(super) unsafe fn upload_yuvs(&mut self, rec: &Recording) -> Result<Vec<YuvView>, GpuError> {
        unsafe {
            let count = self.count;
            let max = self.max_size as u32;
            let mut views = Vec::with_capacity(rec.yuvs.len());
            // The most the copies can take: every plane of every picture.
            let mut most = 0usize;
            for image in &rec.yuvs {
                let key = Arc::as_ptr(image) as usize;
                if self
                    .yuvs
                    .get(&key)
                    .is_some_and(|t| !t.image.upgrade().is_some_and(|i| Arc::ptr_eq(&i, image)))
                {
                    // The address was reused by another picture.
                    let t = self.yuvs.remove(&key).unwrap();
                    for p in t.planes {
                        self.free_image(p);
                    }
                }
                let planes = image.textures();
                if planes
                    .iter()
                    .any(|&(w, h, _)| w == 0 || h == 0 || w > max || h > max)
                {
                    views.push(YuvView::Nothing);
                    continue;
                }
                let half = image.deep();
                let bytes_per = if half { 2 } else { 1 };
                if !self.yuvs.contains_key(&key) {
                    let mut made = Vec::with_capacity(planes.len());
                    for &(w, h, channels) in &planes {
                        let format = match (channels, half) {
                            (2, false) => FORMAT_R8G8_UNORM,
                            (_, false) => FORMAT_R8_UNORM,
                            (2, true) => FORMAT_R16G16_SFLOAT,
                            (_, true) => FORMAT_R16_SFLOAT,
                        };
                        let usage = USAGE_SAMPLED | USAGE_TRANSFER_DST;
                        match self.image(format, w as i32, h as i32, usage, ASPECT_COLOR, true) {
                            Ok(img) => made.push(img),
                            Err(e) => {
                                for img in made {
                                    self.free_image(img);
                                }
                                return Err(e);
                            }
                        }
                    }
                    let bytes = planes
                        .iter()
                        .map(|&(w, h, c)| (w * h * c) as usize * bytes_per)
                        .sum();
                    self.yuvs.insert(
                        key,
                        YuvTex {
                            image: Arc::downgrade(image),
                            versions: vec![u64::MAX; made.len()],
                            planes: made,
                            half,
                            used: count,
                            bytes,
                        },
                    );
                }
                let t = self.yuvs.get_mut(&key).unwrap();
                t.used = count;
                most += planes
                    .iter()
                    .map(|&(w, h, c)| ((w * h * c) as usize * bytes_per).next_multiple_of(16))
                    .sum::<usize>();
                let v = |i: usize| t.planes.get(i).map_or(NULL, |p| p.view);
                let chroma = v(1);
                let scale = if t.half { HALF_CODE_SCALE } else { 1.0 };
                views.push(YuvView::Planes(
                    [v(0), chroma, t.planes.get(2).map_or(chroma, |p| p.view)],
                    image.yuv_color().convert(scale),
                ));
            }
            if most == 0 {
                return Ok(views);
            }
            // Each picture's planes that moved, copied into the staging
            // buffer with the picture locked (so its planes are of one
            // write): (picture's key, plane, staging offset, size).
            let mut copies: Vec<(usize, usize, usize, (u32, u32))> = Vec::new();
            let mut staged = 0usize;
            for (image, view) in rec.yuvs.iter().zip(&views) {
                if matches!(view, YuvView::Nothing) {
                    continue;
                }
                let key = Arc::as_ptr(image) as usize;
                let read = image.read();
                let planes = image.textures();
                let t = &self.yuvs[&key];
                let half = t.half;
                let moved: Vec<usize> = (0..planes.len())
                    .filter(|&i| t.versions[i] != read.version(i))
                    .collect();
                if moved.is_empty() {
                    continue;
                }
                if self
                    .yuv_staging
                    .as_ref()
                    .is_none_or(|b| (b.size as usize) < most)
                {
                    self.ensure_buffer(
                        |s| &mut s.yuv_staging,
                        most as u64,
                        BUFFER_TRANSFER_SRC,
                        false,
                    )?;
                }
                let ptr = self.yuv_staging.as_ref().unwrap().ptr;
                for i in moved {
                    let (w, h, c) = planes[i];
                    let row = (w * c) as usize * if half { 2 } else { 1 };
                    let len = row * h as usize;
                    let dst = std::slice::from_raw_parts_mut(ptr.add(staged), len);
                    if half {
                        read.copy_half(i, dst, row);
                    } else {
                        read.copy8(i, dst, row);
                    }
                    copies.push((key, i, staged, (w, h)));
                    staged += len.next_multiple_of(16);
                    self.yuvs.get_mut(&key).unwrap().versions[i] = read.version(i);
                }
            }
            if copies.is_empty() {
                return Ok(views);
            }
            let buffer = self.yuv_staging.as_ref().unwrap().buffer;
            let mut barriers = Vec::new();
            for &(key, i, _, _) in &copies {
                let t = self.yuvs.get_mut(&key).unwrap();
                transition(&mut barriers, &mut t.planes[i], LAYOUT_TRANSFER_DST);
            }
            self.barrier(&barriers);
            for &(key, i, offset, (w, h)) in &copies {
                let region = VkBufferImageCopy {
                    bufferOffset: offset as u64,
                    bufferRowLength: 0,
                    bufferImageHeight: 0,
                    imageSubresource: layers(ASPECT_COLOR),
                    imageOffset: VkOffset3D::default(),
                    imageExtent: VkExtent3D {
                        width: w,
                        height: h,
                        depth: 1,
                    },
                };
                let dst = self.yuvs[&key].planes[i].image;
                (self.vk.vkCmdCopyBufferToImage)(
                    self.cmd,
                    buffer,
                    dst,
                    LAYOUT_TRANSFER_DST,
                    1,
                    &region,
                );
                self.uploads += 1;
            }
            let mut barriers = Vec::new();
            for &(key, i, _, _) in &copies {
                let t = self.yuvs.get_mut(&key).unwrap();
                transition(&mut barriers, &mut t.planes[i], LAYOUT_SHADER_READ_ONLY);
            }
            self.barrier(&barriers);
            Ok(views)
        }
    }

    /// Free the planes of the pictures gone or not drawn lately (none of
    /// them is in the frame just submitted).
    pub(super) unsafe fn sweep_yuvs(&mut self) {
        unsafe {
            let count = self.count;
            let stale: Vec<usize> = self
                .yuvs
                .iter()
                .filter(|(_, t)| {
                    t.image.strong_count() == 0
                        || count.saturating_sub(t.used) >= TEXTURE_KEEP_FRAMES
                })
                .map(|(k, _)| *k)
                .collect();
            for k in stale {
                let t = self.yuvs.remove(&k).unwrap();
                for p in t.planes {
                    self.free_image(p);
                }
            }
        }
    }

    /// Free every picture's planes (the executor is going away).
    pub(super) unsafe fn free_yuvs(&mut self) {
        unsafe {
            for (_, t) in std::mem::take(&mut self.yuvs) {
                for p in t.planes {
                    self.free_image(p);
                }
            }
        }
    }
}
