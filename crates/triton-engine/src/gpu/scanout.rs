use super::*;
use crate::platform::{egl::Egl, scanout::linux::publish_read};
use std::os::fd::OwnedFd;

/// Only an opaque, unmodified, pixel-matched final image may obscure every
/// earlier batch. A small unmodified cursor can be drawn onto the scanout buffer.
impl DrawList {
    pub(crate) fn scanout_cursor(&self, w: u32, h: u32) -> Option<(ImageId, ImageInstance)> {
        let DrawBatch::Images {
            image_id,
            instances,
            crossfade_to: None,
            edge_fade: None,
            scissor,
            ..
        } = self.batches.last()?
        else {
            return None;
        };
        let [i] = instances.as_slice() else {
            return None;
        };
        if i.dst[2] > 256.
            || i.dst[3] > 256.
            || i.radii != [0.; 4]
            || i.fx != [0.; 4]
            || i.xf != [0.; 4]
            || i.misc[2] != 0.
            || i.misc[3] != 1.
            || i.uv0 != [0., 0., 1., 1.]
            || scissor.is_some_and(|s| s.x != 0 || s.y != 0 || s.w != w as i32 || s.h != h as i32)
        {
            return None;
        }
        Some((*image_id, *i))
    }
    pub(crate) fn scanout_image(&self, w: u32, h: u32) -> Option<(ImageId, bool)> {
        let DrawBatch::Images {
            image_id,
            instances,
            scissor,
            crossfade_to: None,
            edge_fade: None,
            ..
        } = self
            .batches
            .iter()
            .rev()
            .nth(usize::from(self.scanout_cursor(w, h).is_some()))?
        else {
            return None;
        };
        let [item] = instances.as_slice() else {
            return None;
        };
        if scissor
            .is_some_and(|s| s.x > 0 || s.y > 0 || s.x + s.w < w as i32 || s.y + s.h < h as i32)
            || item.dst[0] != 0.
            || item.dst[1] != 0.
            || !(0.0..=1.0).contains(&(w as f32 - item.dst[2]))
            || !(0.0..=1.0).contains(&(h as f32 - item.dst[3]))
            || item.misc[0] != IMAGE_CLIP_ROUNDED
            || item.misc[2] != 0.
            || item.misc[3] != 1.
            || item.radii != [0.; 4]
            || item.fx != [0.; 4]
            || item.xf != [0.; 4]
        {
            return None;
        }
        let flip = item.uv0 == [0., 1., 1., -1.];
        (flip || item.uv0 == [0., 0., 1., 1.]).then_some((*image_id, flip))
    }
}

impl Gpu {
    pub(crate) fn can_scanout(&self, id: ImageId, size: (u32, u32)) -> bool {
        self.image_textures
            .get(&id)
            .and_then(|t| t.external.as_ref())
            .is_some_and(|e| {
                let b = &e.buffer;
                size.0.checked_sub(b.width).is_some_and(|gap| gap <= 1)
                    && size.1.checked_sub(b.height).is_some_and(|gap| gap <= 1)
                    && matches!(&b.fourcc.to_le_bytes(), b"XR24" | b"XB24")
            })
    }

    pub(crate) fn release_reads(&self, egl: &Egl, list: &DrawList) {
        let mut external = list
            .batches
            .iter()
            .filter_map(|batch| match batch {
                DrawBatch::Images {
                    image_id,
                    crossfade_to,
                    ..
                } => Some([Some(*image_id), *crossfade_to]),
                _ => None,
            })
            .flatten()
            .flatten()
            .filter_map(|id| self.image_textures.get(&id)?.external.as_ref())
            .peekable();
        if external.peek().is_some()
            && let Some(fd) = egl.read_fence(&self.gl)
        {
            for image in external {
                publish_read(&image.buffer, &fd);
            }
        }
    }

    /// A guest can immediately write the same VirtIO resource again. Blit to
    /// an independent scanout BO and fence the guest read, never lease guest
    /// memory to a compositor which can hold its front buffer indefinitely.
    pub(crate) fn scanout_blit(
        &self,
        egl: &Egl,
        src: ImageId,
        dst: ImageId,
        flip: bool,
        cursor: Option<(ImageId, ImageInstance)>,
    ) -> Option<OwnedFd> {
        let source = self.image_textures.get(&src)?;
        let target = self.image_textures.get(&dst)?;
        let cursor = match cursor {
            Some((id, mut item)) => {
                let tex = self.image_textures.get(&id)?;
                if tex.external.is_some() {
                    return None;
                }
                // Raw scanout BOs have row zero at the top. The UI shader
                // normally draws into an EGL window with the opposite origin.
                item.dst[1] = target.height as f32 - item.dst[1] - item.dst[3];
                item.uv0 = [0., 1., 1., -1.];
                Some((tex.tex, item))
            }
            None => None,
        };
        let data = &source.external.as_ref()?.buffer;
        let (w, h) = (target.width, target.height);
        if w < source.width || h < source.height || w - source.width > 1 || h - source.height > 1 {
            return None;
        }
        let gl = &self.gl;
        // SAFETY: the runtime holds the shared EGL context current. Both
        // imported textures are live and framebuffer completeness is checked.
        unsafe {
            let read = gl.create_framebuffer().ok()?;
            let Ok(draw) = gl.create_framebuffer() else {
                gl.delete_framebuffer(read);
                return None;
            };
            let ok = attach_and_check_fbo(gl, read, source.tex).is_ok()
                && attach_and_check_fbo(gl, draw, target.tex).is_ok();
            if ok {
                gl.disable(glow::SCISSOR_TEST);
                gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(read));
                gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(draw));
                // Fractional scales round the host width up while EDID modes
                // may round down. Preserve 1:1 pixels and clear only the seam.
                if w != source.width || h != source.height {
                    gl.enable(glow::SCISSOR_TEST);
                    gl.clear_color(0., 0., 0., 1.);
                    if w != source.width {
                        gl.scissor(source.width as i32, 0, 1, h as i32);
                        gl.clear(glow::COLOR_BUFFER_BIT);
                    }
                    if h != source.height {
                        gl.scissor(0, source.height as i32, w as i32, 1);
                        gl.clear(glow::COLOR_BUFFER_BIT);
                    }
                    gl.disable(glow::SCISSOR_TEST);
                }
                let (w, h) = (source.width as i32, source.height as i32);
                let (y0, y1) = if flip { (h, 0) } else { (0, h) };
                gl.blit_framebuffer(
                    0,
                    y0,
                    w,
                    y1,
                    0,
                    0,
                    w,
                    h,
                    glow::COLOR_BUFFER_BIT,
                    glow::NEAREST,
                );
                if let Some((texture, item)) = cursor {
                    gl.viewport(0, 0, target.width as i32, target.height as i32);
                    gl.enable(glow::BLEND);
                    gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
                    gl.active_texture(glow::TEXTURE0 + UNIT_CORNER_LUT.cast_unsigned());
                    gl.bind_texture(glow::TEXTURE_2D, Some(self.corner_lut_tex));
                    self.draw_images_inner(
                        &mut BatchState::default(),
                        target.width,
                        target.height,
                        None,
                        texture,
                        None,
                        &[item],
                    );
                }
                gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            }
            gl.delete_framebuffer(read);
            gl.delete_framebuffer(draw);
            if !ok || gl.get_error() != glow::NO_ERROR {
                return None;
            }
        }
        let fence = egl.read_fence(gl)?;
        let output = &target.external.as_ref()?.buffer;
        (publish_read(data, &fence)
            && crate::platform::scanout::linux::publish_write(output, &fence))
        .then_some(fence)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fullscreen_requires_an_unobstructed_pixel_matched_image() {
        let image = ImageInstance {
            dst: [0., 0., 640., 480.],
            uv0: [0., 0., 1., 1.],
            misc: [IMAGE_CLIP_ROUNDED, 0., 0., 1.],
            ..Default::default()
        };
        let batch = |item| DrawBatch::Images {
            image_id: ImageId(1),
            crossfade_to: None,
            revisions: [1, 0],
            scissor: None,
            edge_fade: None,
            instances: vec![item],
        };
        let mut list = DrawList::default();
        list.batches.push(batch(image));
        assert_eq!(list.scanout_image(640, 480), Some((ImageId(1), false)));
        assert_eq!(list.scanout_image(641, 480), Some((ImageId(1), false)));
        assert_eq!(list.scanout_image(642, 480), None);
        list.batches.push(batch(ImageInstance {
            dst: [1., 1., 24., 24.],
            ..image
        }));
        assert!(list.scanout_cursor(640, 480).is_some());
        assert_eq!(list.scanout_image(640, 480), Some((ImageId(1), false)));
        list.batches.clear();
        list.batches.push(batch(ImageInstance {
            uv0: [0., 1., 1., -1.],
            ..image
        }));
        assert_eq!(list.scanout_image(640, 480), Some((ImageId(1), true)));
        list.batches.push(batch(ImageInstance {
            uv0: [0., 0., 0.5, 0.5],
            ..image
        }));
        assert_eq!(list.scanout_image(640, 480), None);
    }
}
