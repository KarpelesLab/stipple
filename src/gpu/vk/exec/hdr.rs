//! Extended-range frames (a window that asked for HDR output, on a display
//! that shows light past SDR white: see `super::super::hdr`): drawn into
//! `R16G16B16A16_SFLOAT` targets, the frame's and its layers', through a
//! render pass and pipelines made for that format the first time such a
//! frame is drawn. The targets hold the colors as an SDR frame's do, the
//! sRGB encoding carried on past 1 for a PQ or HLG picture's highlights,
//! which the YUV shader puts at the display's headroom; the frame is then
//! copied into an encoded extended sRGB swapchain image as it is, or, into
//! a linear one, decoded first by one more pass (`decode.frag`) into a
//! target of its own. Should any of it not be made, such frames are drawn
//! SDR from then on.

use super::*;

/// The decoding pass into a linear extended sRGB swapchain: its pipeline,
/// its descriptor set (the frame's color, nearest), a quad covering the
/// target, and the target it decodes into.
pub(super) struct Decode {
    pipeline: VkPipeline,
    pool: VkDescriptorPool,
    set: VkDescriptorSet,
    /// The view `set` holds (the frame's color it was last set to).
    bound: VkImageView,
    quad: HostBuffer,
    target: Option<Surface2>,
}

/// The quad's vertices: `[x, y, u, v]` from 0 to 1 across the target,
/// which `XF` takes to clip space.
const QUAD: [f32; 24] = [
    0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 1.0, //
    1.0, 0.0, 1.0, 0.0, 1.0, 1.0, 1.0, 1.0, 0.0, 1.0, 0.0, 1.0,
];
/// `scene.vert`'s scale and offset taking 0 to 1 to clip space.
const XF: [f32; 4] = [2.0, 2.0, -1.0, -1.0];

impl VkExecutor {
    /// The render pass for `format`'s color targets (the scratch's, an
    /// extended-range frame's, or an SDR frame's).
    pub(super) fn pass_for(&self, format: u32) -> VkRenderPass {
        match format {
            FORMAT_R8_UNORM => self.scratch_pass,
            FORMAT_R16G16B16A16_SFLOAT => self.hdr_pass,
            _ => self.color_pass,
        }
    }

    /// Whether frames can be drawn extended-range: the render pass and the
    /// pipelines that draw into its targets (source-over's; the other
    /// modes' when first drawn with), made the first time a frame asks.
    /// Should any not be made, such frames are drawn SDR from then on.
    pub(super) unsafe fn extended_ready(&mut self) -> bool {
        if self.hdr_pass != NULL {
            return true;
        }
        if self.no_hdr {
            return false;
        }
        unsafe {
            let made = self.make_extended();
            if let Err(e) = &made {
                for (_, p) in std::mem::take(&mut self.hdr_pipes) {
                    (self.vk.vkDestroyPipeline)(self.device, p, std::ptr::null());
                }
                if self.hdr_pass != NULL {
                    (self.vk.vkDestroyRenderPass)(self.device, self.hdr_pass, std::ptr::null());
                    self.hdr_pass = NULL;
                }
                self.no_hdr = true;
                static SAID: std::sync::Once = std::sync::Once::new();
                SAID.call_once(|| {
                    eprintln!("stipple: Vulkan can't draw extended-range frames ({e}); HDR output is drawn SDR")
                });
            }
            made.is_ok()
        }
    }

    unsafe fn make_extended(&mut self) -> Result<(), GpuError> {
        unsafe {
            self.hdr_pass = self.render_pass(FORMAT_R16G16B16A16_SFLOAT)?;
            for pipe in Pipe::ALL.into_iter().filter(|p| !p.on_scratch()) {
                let p = self.variant(pipe, BlendMode::Normal, true)?;
                self.hdr_pipes.insert((pipe, BlendMode::Normal), p);
            }
            Ok(())
        }
    }

    /// A hardware buffer's own pipeline (`ahb`: source-over, through its
    /// conversion's `layout`) for extended-range targets, made the first
    /// time it is drawn into one; `None` if it isn't made.
    pub(super) unsafe fn extended_own(
        &mut self,
        own: VkPipeline,
        layout: VkPipelineLayout,
    ) -> Option<VkPipeline> {
        if let Some(&p) = self.hdr_own.get(&own) {
            return Some(p);
        }
        unsafe {
            let n = std::ptr::null();
            let vs = self.shader(shaders::QUAD_VERT).ok()?;
            let Ok(fs) = self.shader(shaders::QUAD_FRAG) else {
                (self.vk.vkDestroyShaderModule)(self.device, vs, n);
                return None;
            };
            let made = self.pipeline_in(
                Pipe::Quads,
                BlendMode::Normal,
                (vs, fs),
                layout,
                self.hdr_pass,
            );
            (self.vk.vkDestroyShaderModule)(self.device, vs, n);
            (self.vk.vkDestroyShaderModule)(self.device, fs, n);
            let p = made.ok()?;
            self.hdr_own.insert(own, p);
            Some(p)
        }
    }

    /// Record the decoding pass of the frame (extended-range, drawn) into
    /// the decode target, made `w`×`h`; returns that target's image, ready
    /// to be copied out.
    pub(super) unsafe fn decode_frame(&mut self, w: i32, h: i32) -> Result<VkImage, GpuError> {
        unsafe {
            if self.decode.is_none() {
                self.decode = Some(self.make_decode()?);
            }
            let mut d = self.decode.take().unwrap();
            let r = self.record_decode(&mut d, w, h);
            self.decode = Some(d);
            r
        }
    }

    unsafe fn make_decode(&mut self) -> Result<Decode, GpuError> {
        unsafe {
            let dev = self.device;
            let n = std::ptr::null();
            let vs = self.shader(shaders::SCENE_VERT)?;
            let fs = match self.shader(shaders::DECODE_FRAG) {
                Ok(m) => m,
                Err(e) => {
                    (self.vk.vkDestroyShaderModule)(dev, vs, n);
                    return Err(e);
                }
            };
            // The resolve's state: source-over onto the cleared target is
            // the decoded frame, and the cleared stencil passes.
            let made = self.pipeline_in(
                Pipe::Resolve,
                BlendMode::Normal,
                (vs, fs),
                self.layout,
                self.hdr_pass,
            );
            (self.vk.vkDestroyShaderModule)(dev, vs, n);
            (self.vk.vkDestroyShaderModule)(dev, fs, n);
            let pipeline = made?;
            let size = VkDescriptorPoolSize {
                ty: DESCRIPTOR_COMBINED_IMAGE_SAMPLER,
                descriptorCount: 3,
            };
            let pi = VkDescriptorPoolCreateInfo {
                sType: ST_DESCRIPTOR_POOL_CREATE_INFO,
                pNext: n,
                flags: 0,
                maxSets: 1,
                poolSizeCount: 1,
                pPoolSizes: &size,
            };
            let mut pool = NULL;
            let mut set = NULL;
            let pooled = check(
                (self.vk.vkCreateDescriptorPool)(dev, &pi, n, &mut pool),
                "vkCreateDescriptorPool",
            )
            .and_then(|()| {
                let ai = VkDescriptorSetAllocateInfo {
                    sType: ST_DESCRIPTOR_SET_ALLOCATE_INFO,
                    pNext: n,
                    descriptorPool: pool,
                    descriptorSetCount: 1,
                    pSetLayouts: &self.set_layout,
                };
                check(
                    (self.vk.vkAllocateDescriptorSets)(dev, &ai, &mut set),
                    "vkAllocateDescriptorSets",
                )
            })
            .and_then(|()| {
                let bytes = std::mem::size_of_val(&QUAD) as u64;
                self.host_buffer(bytes, BUFFER_VERTEX, false)
            });
            match pooled {
                Ok(quad) => {
                    std::ptr::copy_nonoverlapping(
                        QUAD.as_ptr() as *const u8,
                        quad.ptr,
                        std::mem::size_of_val(&QUAD),
                    );
                    Ok(Decode {
                        pipeline,
                        pool,
                        set,
                        bound: NULL,
                        quad,
                        target: None,
                    })
                }
                Err(e) => {
                    if pool != NULL {
                        (self.vk.vkDestroyDescriptorPool)(dev, pool, n);
                    }
                    (self.vk.vkDestroyPipeline)(dev, pipeline, n);
                    Err(e)
                }
            }
        }
    }

    unsafe fn record_decode(
        &mut self,
        d: &mut Decode,
        w: i32,
        h: i32,
    ) -> Result<VkImage, GpuError> {
        unsafe {
            if d.target.as_ref().is_none_or(|t| (t.w, t.h) != (w, h)) {
                if let Some(old) = d.target.take() {
                    self.free_surface(old);
                }
                d.target = Some(self.surface(FORMAT_R16G16B16A16_SFLOAT, w, h)?);
            }
            let cmd = self.cmd;
            let frame = self.frame.as_mut().unwrap();
            let view = frame.color.view;
            let mut barriers = Vec::new();
            transition(&mut barriers, &mut frame.color, LAYOUT_SHADER_READ_ONLY);
            let target = d.target.as_mut().unwrap();
            transition(&mut barriers, &mut target.color, LAYOUT_COLOR_ATTACHMENT);
            transition(
                &mut barriers,
                &mut target.stencil,
                LAYOUT_DEPTH_STENCIL_ATTACHMENT,
            );
            let (fb, image) = (target.framebuffer, target.color.image);
            self.barrier(&barriers);
            if d.bound != view {
                let info = VkDescriptorImageInfo {
                    sampler: self.nearest,
                    imageView: view,
                    imageLayout: LAYOUT_SHADER_READ_ONLY,
                };
                let write = VkWriteDescriptorSet {
                    sType: ST_WRITE_DESCRIPTOR_SET,
                    pNext: std::ptr::null(),
                    dstSet: d.set,
                    dstBinding: 0,
                    dstArrayElement: 0,
                    descriptorCount: 1,
                    descriptorType: DESCRIPTOR_COMBINED_IMAGE_SAMPLER,
                    pImageInfo: &info,
                    pBufferInfo: std::ptr::null(),
                    pTexelBufferView: std::ptr::null(),
                };
                (self.vk.vkUpdateDescriptorSets)(self.device, 1, &write, 0, std::ptr::null());
                d.bound = view;
            }
            let area = VkRect2D {
                offset: VkOffset2D::default(),
                extent: VkExtent2D {
                    width: w as u32,
                    height: h as u32,
                },
            };
            let bi = VkRenderPassBeginInfo {
                sType: ST_RENDER_PASS_BEGIN_INFO,
                pNext: std::ptr::null(),
                renderPass: self.hdr_pass,
                framebuffer: fb,
                renderArea: area,
                clearValueCount: 0,
                pClearValues: std::ptr::null(),
            };
            (self.vk.vkCmdBeginRenderPass)(cmd, &bi, SUBPASS_CONTENTS_INLINE);
            let atts = [
                VkClearAttachment {
                    aspectMask: ASPECT_COLOR,
                    colorAttachment: 0,
                    clearValue: VkClearValue::color([0.0; 4]),
                },
                VkClearAttachment {
                    aspectMask: ASPECT_STENCIL,
                    colorAttachment: 0,
                    clearValue: VkClearValue::stencil(0),
                },
            ];
            let rect = VkClearRect {
                rect: area,
                baseArrayLayer: 0,
                layerCount: 1,
            };
            (self.vk.vkCmdClearAttachments)(cmd, 2, atts.as_ptr(), 1, &rect);
            let viewport = VkViewport {
                x: 0.0,
                y: 0.0,
                width: w as f32,
                height: h as f32,
                minDepth: 0.0,
                maxDepth: 1.0,
            };
            (self.vk.vkCmdSetViewport)(cmd, 0, 1, &viewport);
            (self.vk.vkCmdSetScissor)(cmd, 0, 1, &area);
            (self.vk.vkCmdSetStencilReference)(cmd, 3, 0);
            (self.vk.vkCmdBindPipeline)(cmd, BIND_POINT_GRAPHICS, d.pipeline);
            let mut push: record::Push = [0.0; record::PUSH_FLOATS];
            push[record::XF..record::XF + 4].copy_from_slice(&XF);
            (self.vk.vkCmdPushConstants)(
                cmd,
                self.layout,
                SHADER_STAGE_VERTEX | SHADER_STAGE_FRAGMENT,
                0,
                record::PUSH_BYTES,
                push.as_ptr().cast(),
            );
            (self.vk.vkCmdBindDescriptorSets)(
                cmd,
                BIND_POINT_GRAPHICS,
                self.layout,
                0,
                1,
                &d.set,
                0,
                std::ptr::null(),
            );
            let offset = 0u64;
            (self.vk.vkCmdBindVertexBuffers)(cmd, 0, 1, &d.quad.buffer, &offset);
            (self.vk.vkCmdDraw)(cmd, 6, 1, 0, 0);
            (self.vk.vkCmdEndRenderPass)(cmd);
            let mut barriers = Vec::new();
            let target = d.target.as_mut().unwrap();
            transition(&mut barriers, &mut target.color, LAYOUT_TRANSFER_SRC);
            self.barrier(&barriers);
            Ok(image)
        }
    }

    /// Let go of everything extended-range frames made (the device is
    /// idle).
    pub(super) unsafe fn free_extended(&mut self) {
        unsafe {
            let (dev, n) = (self.device, std::ptr::null());
            if let Some(d) = self.decode.take() {
                if let Some(t) = d.target {
                    self.free_surface(t);
                }
                self.free_buffer(d.quad);
                (self.vk.vkDestroyDescriptorPool)(dev, d.pool, n);
                (self.vk.vkDestroyPipeline)(dev, d.pipeline, n);
            }
            for (_, p) in std::mem::take(&mut self.hdr_pipes) {
                (self.vk.vkDestroyPipeline)(dev, p, n);
            }
            for (_, p) in std::mem::take(&mut self.hdr_own) {
                (self.vk.vkDestroyPipeline)(dev, p, n);
            }
            if self.hdr_pass != NULL {
                (self.vk.vkDestroyRenderPass)(dev, self.hdr_pass, n);
                self.hdr_pass = NULL;
            }
        }
    }
}
