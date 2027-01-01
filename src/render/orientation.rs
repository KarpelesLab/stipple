//! The eight EXIF orientations. The header belongs to the file, so raw
//! frame and pixel conversions can keep their original coordinates.

use super::Pixmap;
use crate::geometry::PhysicalSize;

#[derive(Clone, Copy)]
pub(crate) struct Orientation(u16);

impl Orientation {
    /// Read just the inline SHORT for Orientation in IFD0. Do not
    /// follow pointers to thumbnails or additional directories.
    pub(crate) fn from_exif(exif: Option<&[u8]>) -> Self {
        Self(exif.and_then(read_orientation).unwrap_or(1))
    }

    pub(crate) fn size(self, size: PhysicalSize) -> PhysicalSize {
        if self.0 >= 5 {
            PhysicalSize::new(size.height, size.width)
        } else {
            size
        }
    }

    pub(crate) fn apply(self, mut bitmap: Pixmap) -> Pixmap {
        let size = bitmap.size();
        let (width, height) = (size.width as usize, size.height as usize);
        if self.0 == 1 || width == 0 || height == 0 {
            return bitmap;
        }
        let pixels = bitmap.as_bytes_mut().as_chunks_mut::<4>().0;
        match self.0 {
            2 => {
                for row in pixels.chunks_exact_mut(width) {
                    row.reverse();
                }
            }
            3 => pixels.reverse(),
            4 => {
                for y in 0..height / 2 {
                    let (top, bottom) = pixels.split_at_mut((height - y - 1) * width);
                    top[y * width..][..width].swap_with_slice(&mut bottom[..width]);
                }
            }
            5..=8 => {
                // Transpose in tiles so the writes touch only a handful
                // of cache lines at a time on a large phone photo.
                let mut output = Pixmap::new(self.size(size));
                let dst = output.as_bytes_mut().as_chunks_mut::<4>().0;
                let flip_x = matches!(self.0, 6 | 7);
                let flip_y = matches!(self.0, 7 | 8);
                for x0 in (0..width).step_by(32) {
                    let x1 = (x0 + 32).min(width);
                    for (y, row) in pixels.chunks_exact(width).enumerate() {
                        let x_out = if flip_x { height - 1 - y } else { y };
                        for (offset, &pixel) in row[x0..x1].iter().enumerate() {
                            let x = x0 + offset;
                            let y_out = if flip_y { width - 1 - x } else { x };
                            dst[y_out * height + x_out] = pixel;
                        }
                    }
                }
                return output;
            }
            _ => (),
        }
        bitmap
    }
}

fn read_orientation(bytes: &[u8]) -> Option<u16> {
    let bytes = bytes.strip_prefix(b"Exif\0\0").unwrap_or(bytes);
    let little = match bytes.get(..4)? {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return None,
    };
    let short = if little {
        u16::from_le_bytes
    } else {
        u16::from_be_bytes
    };
    let long = if little {
        u32::from_le_bytes
    } else {
        u32::from_be_bytes
    };
    let offset = long(bytes.get(4..8)?.try_into().ok()?) as usize;
    if offset < 8 {
        return None;
    }
    let directory = bytes.get(offset..)?;
    let count = short(directory.get(..2)?.try_into().ok()?) as usize;
    for entry in directory[2..].as_chunks::<12>().0.iter().take(count) {
        if short([entry[0], entry[1]]) == 274
            && short([entry[2], entry[3]]) == 3
            && long([entry[4], entry[5], entry[6], entry[7]]) == 1
        {
            let value = short([entry[8], entry[9]]);
            return (1..=8).contains(&value).then_some(value);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::AnimatedImage;

    #[test]
    fn all_eight_orders_keep_pixel_channels_together() {
        // A non-square, non-symmetric image, including translucent pixels.
        let pixels = (1..=6).flat_map(|x| [x, x + 10, x + 20, 200 + x]).collect();
        let source = Pixmap::from_rgba8(PhysicalSize::new(3, 2), pixels);
        let cases = [
            [1, 2, 3, 4, 5, 6],
            [3, 2, 1, 6, 5, 4],
            [6, 5, 4, 3, 2, 1],
            [4, 5, 6, 1, 2, 3],
            [1, 4, 2, 5, 3, 6],
            [4, 1, 5, 2, 6, 3],
            [6, 3, 5, 2, 4, 1],
            [3, 6, 2, 5, 1, 4],
        ];
        for (i, order) in cases.into_iter().enumerate() {
            let o = Orientation(i as u16 + 1);
            let result = o.apply(source.clone());
            let expected = if i < 4 {
                source.size()
            } else {
                PhysicalSize::new(2, 3)
            };
            assert_eq!(result.size(), expected);
            for (p, n) in result.as_bytes().as_chunks::<4>().0.iter().zip(order) {
                assert_eq!(*p, [n, n + 10, n + 20, 200 + n]);
            }
        }
    }

    #[test]
    fn reads_either_byte_order_ignoring_unrelated_tags_and_bad_metadata() {
        let big = b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0";
        let little = b"Exif\0\0II*\0\x08\0\0\0\x02\0\x0f\x01\x02\0\x02\0\0\0ab\0\0\x12\x01\x03\0\x01\0\0\0\x08\0\0\0";
        for (data, value) in [(big.as_slice(), 6), (little.as_slice(), 8)] {
            assert_eq!(read_orientation(data), Some(value));
            for cut in 0..data.len() {
                assert_eq!(Orientation::from_exif(Some(&data[..cut])).0, 1);
            }
        }
        let mut wrong = *big;
        wrong[19] = 9;
        assert_eq!(read_orientation(&wrong), None);
        wrong[4..8].fill(255);
        assert_eq!(read_orientation(&wrong), None);
    }

    #[test]
    fn oriented_jpeg_agrees_with_the_raw_decoder_and_single_frame_playback() {
        let (w, h) = (65, 37);
        let data: Vec<_> = (0..w * h)
            .flat_map(|i| [(i % w) as u8 * 3, (i / w) as u8 * 5, 72, 255])
            .collect();
        let tag = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
        let metadata = oxideav_mjpeg::Metadata::default().with_exif(tag.to_vec());
        let options = oxideav_mjpeg::EncodeOptions::default().with_metadata(metadata);
        let jpeg = oxideav_mjpeg::encode_rgba8(w, h, &data, &options).unwrap();
        let raw = Pixmap::decode_unoriented(&jpeg).unwrap();
        assert_eq!(raw.size(), PhysicalSize::new(w, h));
        let pic = Pixmap::decode(&jpeg).unwrap();
        assert_eq!(pic.size(), PhysicalSize::new(h, w));
        for y in 0..h {
            for x in 0..w {
                assert_eq!(pic.pixel(h - 1 - y, x), raw.pixel(x, y));
            }
        }
        let clip = AnimatedImage::decode(&jpeg).unwrap();
        assert_eq!(clip.frame_count(), 1);
        assert_eq!(clip.frame(0).unwrap().as_ref(), &pic);
        assert_eq!(
            Pixmap::decode_limited(&jpeg, u64::from(w * h)).unwrap(),
            pic
        );
    }
}
