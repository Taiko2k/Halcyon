//! Records: one box that is drawn many times, each with a cover of its own, in the lasers layer.
//! Covers are compressed ([`crate::records::cover`]) and are copied to the graphics card a few in each
//! frame; until then, and without one, a record has a plain sleeve. The look is in shaders/record.frag.

use std::collections::{HashMap, VecDeque};

use anyhow::Result;
use ash::vk;
use glam::{Mat4, Vec4};
use halcyon_records::{HALF, HALF_THICK};

use super::device::VkContext;
use super::image::{HostBuffer, barriers};
use super::scene::{LaserLayer, PushConstants};
use super::shaders::{ShaderSet, module};
use crate::records::cover::{self, Cover};

/// So many covers are copied in a frame; one for the hand comes first.
const PER_FRAME: usize = 6;
/// So many covers of records that are gone are kept.
const SPARE: usize = 128;
/// Records at most, with some more for those that vanish and for covers that are replaced.
const SETS: u32 = (crate::records::MOST + SPARE) as u32 + 256;

#[repr(C)]
#[derive(Clone, Copy)]
struct Vertex {
    pos: [f32; 3],
    normal: [f32; 3],
    uv: [f32; 2],
    /// 0 the front, 1 the back, 2 the spine, 3 the other edges.
    part: u32,
}

/// One to draw.
#[derive(Clone, Copy, Debug)]
pub struct Drawn {
    pub id: u32,
    pub model: Mat4,
    /// Aimed at or held, 0 to 1.
    pub lit: f32,
    pub playing: f32,
}

struct Image {
    image: vk::Image,
    mem: vk::DeviceMemory,
    view: vk::ImageView,
    set: vk::DescriptorSet,
    side: u32,
}

pub struct RecordLayer {
    device: ash::Device,
    formats: [vk::Format; 2],
    layout: vk::PipelineLayout,
    image_layout: vk::DescriptorSetLayout,
    pool: vk::DescriptorPool,
    sampler: vk::Sampler,
    frame: vk::DescriptorSet,
    pipe: vk::Pipeline,
    vertices: HostBuffer,
    /// For records without a cover: one black block.
    plain: Image,
    plain_ready: bool,
    covers: HashMap<u32, Image>,
    /// Of records that are gone, to be used again.
    spare: Vec<Image>,
    waiting: VecDeque<(u32, Cover)>,
    /// What the frame before copied from.
    used: Vec<HostBuffer>,
    compressed: bool,
}

/// The box, as triangles, counter-clockwise from outside.
fn sleeve() -> Vec<Vertex> {
    let h = [HALF, HALF, HALF_THICK];
    // The axis of a side, which way, and the axes that are right and up on it as one looks at it.
    let sides = [(2, 1.0, (0, 1.0), 1, 0), (2, -1.0, (0, -1.0), 1, 1), (0, -1.0, (2, 1.0), 1, 2), (0, 1.0, (2, -1.0), 1, 3), (1, 1.0, (0, 1.0), 2, 3), (1, -1.0, (0, 1.0), 2, 3)];
    let mut out = Vec::new();
    for (axis, sign, (right, r), up, part) in sides {
        let corner = |x: f32, y: f32| {
            let (mut pos, mut normal) = ([0.0; 3], [0.0; 3]);
            (pos[axis], normal[axis]) = (h[axis] * sign, sign);
            pos[right] = x * r * h[right];
            // Seen from above, up is away from the viewer.
            pos[up] = y * h[up] * if axis == 1 { -sign } else { 1.0 };
            Vertex { pos, normal, uv: [x * 0.5 + 0.5, 0.5 - y * 0.5], part }
        };
        let [a, b, c, d] = [corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)];
        out.extend([a, b, c, a, c, d]);
    }
    out
}

fn slice<T: Copy>(of: &[T]) -> &[u8] {
    // SAFETY: only used for plain numbers without padding.
    unsafe { std::slice::from_raw_parts(of.as_ptr().cast(), size_of_val(of)) }
}

impl RecordLayer {
    /// Drawn in the pass of `lasers`, with its cameras. Dropped before it.
    pub fn new(vkc: &VkContext, shaders: &ShaderSet, lasers: &LaserLayer, color: vk::Format, depth: vk::Format) -> Result<Self> {
        let d = &vkc.device;
        let (frame_layout, frame) = lasers.frame_set();
        // The same question decides whether the device was made with it.
        let compressed = vkc.compressed;
        if !compressed {
            log::warn!("[records] this graphics card can't read compressed pictures: records stay without covers");
        }
        unsafe {
            let bindings = [vk::DescriptorSetLayoutBinding::default().binding(0).descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER).descriptor_count(1).stage_flags(vk::ShaderStageFlags::FRAGMENT)];
            let image_layout = d.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings), None)?;
            let sizes = [vk::DescriptorPoolSize { ty: vk::DescriptorType::COMBINED_IMAGE_SAMPLER, descriptor_count: SETS }];
            let pool = d.create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default().max_sets(SETS).flags(vk::DescriptorPoolCreateFlags::FREE_DESCRIPTOR_SET).pool_sizes(&sizes), None)?;
            let sampler = d.create_sampler(
                &vk::SamplerCreateInfo::default()
                    .mag_filter(vk::Filter::LINEAR)
                    .min_filter(vk::Filter::LINEAR)
                    .mipmap_mode(vk::SamplerMipmapMode::LINEAR)
                    .max_lod(vk::LOD_CLAMP_NONE)
                    // Most lie flat and are seen at a low angle.
                    .anisotropy_enable(true)
                    .max_anisotropy(8.0)
                    .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                    .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE),
                None,
            )?;
            let ranges = [vk::PushConstantRange { stage_flags: vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT, offset: 0, size: size_of::<PushConstants>() as u32 }];
            let layout = d.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&[frame_layout, image_layout]).push_constant_ranges(&ranges), None)?;
            let formats = [color, depth];
            let pipe = Self::build(d, layout, shaders, formats)?;
            let mesh = sleeve();
            let vertices = HostBuffer::new(vkc, size_of_val(&mesh[..]) as u64, vk::BufferUsageFlags::VERTEX_BUFFER)?;
            std::ptr::copy_nonoverlapping(slice(&mesh).as_ptr(), vertices.ptr, vertices.size as usize);
            let plain = image(vkc, pool, image_layout, sampler, 4, if compressed { COMPRESSED } else { vk::Format::R8G8B8A8_SRGB })?;
            Ok(Self { device: d.clone(), formats, layout, image_layout, pool, sampler, frame, pipe, vertices, plain, plain_ready: false, covers: HashMap::new(), spare: Vec::new(), waiting: VecDeque::new(), used: Vec::new(), compressed })
        }
    }

    fn build(d: &ash::Device, layout: vk::PipelineLayout, shaders: &ShaderSet, [color, depth]: [vk::Format; 2]) -> Result<vk::Pipeline> {
        let vert = module(d, shaders.get("record.vert"))?;
        let frag = module(d, shaders.get("record.frag"))?;
        let stages = [
            vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::VERTEX).module(vert).name(c"main"),
            vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::FRAGMENT).module(frag).name(c"main"),
        ];
        let bindings = [vk::VertexInputBindingDescription { binding: 0, stride: size_of::<Vertex>() as u32, input_rate: vk::VertexInputRate::VERTEX }];
        let attribute = |location, format, offset: usize| vk::VertexInputAttributeDescription { location, binding: 0, format, offset: offset as u32 };
        let attributes = [
            attribute(0, vk::Format::R32G32B32_SFLOAT, std::mem::offset_of!(Vertex, pos)),
            attribute(1, vk::Format::R32G32B32_SFLOAT, std::mem::offset_of!(Vertex, normal)),
            attribute(2, vk::Format::R32G32_SFLOAT, std::mem::offset_of!(Vertex, uv)),
            attribute(3, vk::Format::R32_UINT, std::mem::offset_of!(Vertex, part)),
        ];
        let vi = vk::PipelineVertexInputStateCreateInfo::default().vertex_binding_descriptions(&bindings).vertex_attribute_descriptions(&attributes);
        let ia = vk::PipelineInputAssemblyStateCreateInfo::default().topology(vk::PrimitiveTopology::TRIANGLE_LIST);
        let vp = vk::PipelineViewportStateCreateInfo::default().viewport_count(1).scissor_count(1);
        let rs = vk::PipelineRasterizationStateCreateInfo::default().polygon_mode(vk::PolygonMode::FILL).cull_mode(vk::CullModeFlags::BACK).front_face(vk::FrontFace::COUNTER_CLOCKWISE).line_width(1.0);
        let ms = vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(vk::SampleCountFlags::TYPE_1);
        let ds = vk::PipelineDepthStencilStateCreateInfo::default().depth_test_enable(true).depth_write_enable(true).depth_compare_op(vk::CompareOp::LESS);
        let dynamic = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
        let dy = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic);
        let att = [vk::PipelineColorBlendAttachmentState::default().color_write_mask(vk::ColorComponentFlags::RGBA)];
        let cb = vk::PipelineColorBlendStateCreateInfo::default().attachments(&att);
        let colors = [color];
        let mut rendering = vk::PipelineRenderingCreateInfo::default().view_mask(0b11).color_attachment_formats(&colors).depth_attachment_format(depth);
        let ci = vk::GraphicsPipelineCreateInfo::default()
            .stages(&stages)
            .vertex_input_state(&vi)
            .input_assembly_state(&ia)
            .viewport_state(&vp)
            .rasterization_state(&rs)
            .multisample_state(&ms)
            .depth_stencil_state(&ds)
            .color_blend_state(&cb)
            .dynamic_state(&dy)
            .layout(layout)
            .push_next(&mut rendering);
        let r = unsafe { d.create_graphics_pipelines(vk::PipelineCache::null(), &[ci], None) };
        unsafe {
            d.destroy_shader_module(vert, None);
            d.destroy_shader_module(frag, None);
        }
        Ok(r.map_err(|(_, e)| e)?[0])
    }

    /// Like [`LaserLayer::rebuild`].
    pub fn rebuild(&mut self, shaders: &ShaderSet) -> Result<()> {
        let old = std::mem::replace(&mut self.pipe, Self::build(&self.device, self.layout, shaders, self.formats)?);
        unsafe { self.device.destroy_pipeline(old, None) };
        Ok(())
    }

    /// `first`: before all others.
    pub fn add(&mut self, id: u32, cover: Cover, first: bool) {
        if self.compressed {
            if first { self.waiting.push_front((id, cover)) } else { self.waiting.push_back((id, cover)) }
        }
    }

    pub fn remove(&mut self, id: u32) {
        self.waiting.retain(|w| w.0 != id);
        if let Some(old) = self.covers.remove(&id) {
            self.put_by(old);
        }
    }

    /// Large ones are few, and not worth keeping.
    fn put_by(&mut self, old: Image) {
        if old.side == crate::records::SMALL && self.spare.len() < SPARE {
            self.spare.push(old);
        } else {
            unsafe { self.free(&old) };
        }
    }

    unsafe fn free(&self, i: &Image) {
        unsafe {
            let _ = self.device.free_descriptor_sets(self.pool, &[i.set]);
            self.device.destroy_image_view(i.view, None);
            self.device.destroy_image(i.image, None);
            self.device.free_memory(i.mem, None);
        }
    }

    /// Copies covers that have come, before the pass of the lasers. No frame may be on its way: the
    /// host keeps one in flight and has waited for it.
    pub fn prepare(&mut self, vkc: &VkContext, cmd: vk::CommandBuffer) -> Result<()> {
        for b in self.used.drain(..) {
            unsafe { b.destroy(&self.device) };
        }
        if !self.plain_ready {
            self.plain_ready = true;
            unsafe { self.fill(vkc, cmd, self.plain.image, 4, 1, &[0; 64][..if self.compressed { 8 } else { 64 }])? };
        }
        for _ in 0..PER_FRAME {
            let Some((id, cover)) = self.waiting.pop_front() else { break };
            let spare = self.spare.iter().position(|s| s.side == cover.side).map(|i| self.spare.swap_remove(i));
            let new = match spare {
                Some(s) => s,
                None => match image(vkc, self.pool, self.image_layout, self.sampler, cover.side, COMPRESSED) {
                    Ok(i) => i,
                    // It stays as it is.
                    Err(e) => {
                        log::warn!("[records] no room for a cover: {e:#}");
                        break;
                    }
                },
            };
            unsafe { self.fill(vkc, cmd, new.image, cover.side, cover::levels(cover.side), &cover.blocks)? };
            if let Some(old) = self.covers.insert(id, new) {
                self.put_by(old);
            }
        }
        Ok(())
    }

    unsafe fn fill(&mut self, vkc: &VkContext, cmd: vk::CommandBuffer, image: vk::Image, side: u32, levels: u32, data: &[u8]) -> Result<()> {
        let from = HostBuffer::new(vkc, data.len() as u64, vk::BufferUsageFlags::TRANSFER_SRC)?;
        let mut offset = 0;
        let regions: Vec<_> = (0..levels).map(|l| {
            let side = side >> l;
            let r = vk::BufferImageCopy {
                buffer_offset: offset,
                image_subresource: vk::ImageSubresourceLayers { aspect_mask: vk::ImageAspectFlags::COLOR, mip_level: l, base_array_layer: 0, layer_count: 1 },
                image_extent: vk::Extent3D { width: side, height: side, depth: 1 },
                ..Default::default()
            };
            offset += cover::bytes(side) as u64;
            r
        }).collect();
        let turn = |old, new, src, dst| vk::ImageMemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS).src_access_mask(src)
            .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS).dst_access_mask(dst)
            .old_layout(old).new_layout(new).image(image)
            .subresource_range(vk::ImageSubresourceRange { aspect_mask: vk::ImageAspectFlags::COLOR, base_mip_level: 0, level_count: vk::REMAINING_MIP_LEVELS, base_array_layer: 0, layer_count: 1 });
        unsafe {
            std::ptr::copy_nonoverlapping(data.as_ptr(), from.ptr, data.len());
            barriers(&self.device, cmd, &[turn(vk::ImageLayout::UNDEFINED, vk::ImageLayout::TRANSFER_DST_OPTIMAL, vk::AccessFlags2::NONE, vk::AccessFlags2::TRANSFER_WRITE)]);
            self.device.cmd_copy_buffer_to_image(cmd, from.buffer, image, vk::ImageLayout::TRANSFER_DST_OPTIMAL, &regions);
            barriers(&self.device, cmd, &[turn(vk::ImageLayout::TRANSFER_DST_OPTIMAL, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL, vk::AccessFlags2::TRANSFER_WRITE, vk::AccessFlags2::SHADER_READ)]);
        }
        self.used.push(from);
        Ok(())
    }

    /// After the occluders, before anything that is blended.
    pub fn record(&self, cmd: vk::CommandBuffer, extent: vk::Extent2D, all: &[Drawn]) {
        if all.is_empty() {
            return;
        }
        let d = &self.device;
        unsafe {
            d.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, self.pipe);
            d.cmd_set_viewport(cmd, 0, &[vk::Viewport { x: 0.0, y: 0.0, width: extent.width as f32, height: extent.height as f32, min_depth: 0.0, max_depth: 1.0 }]);
            d.cmd_set_scissor(cmd, 0, &[vk::Rect2D { offset: vk::Offset2D::default(), extent }]);
            d.cmd_bind_vertex_buffers(cmd, 0, &[self.vertices.buffer], &[0]);
            d.cmd_bind_descriptor_sets(cmd, vk::PipelineBindPoint::GRAPHICS, self.layout, 0, &[self.frame], &[]);
            for r in all {
                let cover = self.covers.get(&r.id);
                d.cmd_bind_descriptor_sets(cmd, vk::PipelineBindPoint::GRAPHICS, self.layout, 1, &[cover.unwrap_or(&self.plain).set], &[]);
                // Each sleeve is a little different.
                let own = (r.id as f32 * 0.618_034).fract();
                let pc = [PushConstants::of(r.model, Vec4::new(r.lit, r.playing, f32::from(u8::from(cover.is_some())), own))];
                d.cmd_push_constants(cmd, self.layout, vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT, 0, slice(&pc));
                d.cmd_draw(cmd, (self.vertices.size as usize / size_of::<Vertex>()) as u32, 1, 0, 0);
            }
        }
    }
}

const COMPRESSED: vk::Format = vk::Format::BC1_RGB_SRGB_BLOCK;

fn image(vkc: &VkContext, pool: vk::DescriptorPool, layout: vk::DescriptorSetLayout, sampler: vk::Sampler, side: u32, format: vk::Format) -> Result<Image> {
    let d = &vkc.device;
    unsafe {
        let image = d.create_image(
            &vk::ImageCreateInfo::default()
                .image_type(vk::ImageType::TYPE_2D)
                .format(format)
                .extent(vk::Extent3D { width: side, height: side, depth: 1 })
                .mip_levels(cover::levels(side))
                .array_layers(1)
                .samples(vk::SampleCountFlags::TYPE_1)
                .tiling(vk::ImageTiling::OPTIMAL)
                .usage(vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST),
            None,
        )?;
        let req = d.get_image_memory_requirements(image);
        let ty = vkc.find_memory_type(req.memory_type_bits, vk::MemoryPropertyFlags::DEVICE_LOCAL)?;
        let mem = d.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(ty), None)?;
        d.bind_image_memory(image, mem, 0)?;
        let range = vk::ImageSubresourceRange { aspect_mask: vk::ImageAspectFlags::COLOR, base_mip_level: 0, level_count: vk::REMAINING_MIP_LEVELS, base_array_layer: 0, layer_count: 1 };
        let view = d.create_image_view(&vk::ImageViewCreateInfo::default().image(image).view_type(vk::ImageViewType::TYPE_2D).format(format).subresource_range(range), None)?;
        let set = d.allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(pool).set_layouts(&[layout]))?[0];
        let info = [vk::DescriptorImageInfo { sampler, image_view: view, image_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL }];
        d.update_descriptor_sets(&[vk::WriteDescriptorSet::default().dst_set(set).dst_binding(0).descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER).image_info(&info)], &[]);
        Ok(Image { image, mem, view, set, side })
    }
}

impl Drop for RecordLayer {
    fn drop(&mut self) {
        let d = &self.device;
        unsafe {
            for i in self.covers.values().chain(&self.spare).chain([&self.plain]) {
                self.free(i);
            }
            self.used.iter().for_each(|b| b.destroy(d));
            self.vertices.destroy(d);
            d.destroy_pipeline(self.pipe, None);
            d.destroy_pipeline_layout(self.layout, None);
            d.destroy_descriptor_pool(self.pool, None);
            d.destroy_descriptor_set_layout(self.image_layout, None);
            d.destroy_sampler(self.sampler, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;

    #[test]
    fn every_side_looks_outwards_and_the_cover_is_upright() {
        let v = sleeve();
        assert_eq!(v.len(), 36);
        for t in v.chunks(3) {
            let [a, b, c] = [0, 1, 2].map(|i| Vec3::from(t[i].pos));
            assert!((b - a).cross(c - a).dot(Vec3::from(t[0].normal)) > 0.0, "part {}", t[0].part);
        }
        // The upper left corner of the picture, seen from the front.
        let corner = v.iter().find(|v| v.part == 0 && v.uv == [0.0, 0.0]).unwrap();
        assert!(corner.pos[0] < 0.0 && corner.pos[1] > 0.0 && corner.pos[2] > 0.0);
    }
}
