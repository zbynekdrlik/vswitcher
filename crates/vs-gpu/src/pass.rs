use std::io::Cursor;

use ash::vk;

use crate::Error;
use crate::card::{Card, Object};

/// One compute shader with a set of buffers for every place a slot can have. The next kinds of work
/// (layers, the multiview) are further passes.
pub(crate) struct Pass {
    layout: vk::PipelineLayout,
    pipeline: vk::Pipeline,
    sets: Vec<vk::DescriptorSet>,
}

impl Pass {
    /// `buffers` holds the buffers of every place, in the order of the shader's bindings. `settings` is
    /// the size of the shader's settings in bytes.
    pub(crate) fn new<const N: usize>(
        card: &mut Card,
        spirv: &[u8],
        settings: u32,
        buffers: &[[vk::Buffer; N]],
    ) -> Result<Self, Error> {
        let words = ash::util::read_spv(&mut Cursor::new(spirv))
            .map_err(|_| vk::Result::ERROR_INVALID_SHADER_NV)?;
        let places = buffers.len() as u32;

        let bindings: [_; N] = std::array::from_fn(|i| {
            vk::DescriptorSetLayoutBinding::default()
                .binding(i as u32)
                .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::COMPUTE)
        });
        let info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings);
        // SAFETY: `info` and what it points to live through the call; the same holds for every `info`
        // below.
        let set_layout = unsafe { card.device.create_descriptor_set_layout(&info, None)? };
        card.keep(Object::DescriptorSetLayout(set_layout));

        let set_layouts = [set_layout];
        let ranges = [vk::PushConstantRange::default()
            .stage_flags(vk::ShaderStageFlags::COMPUTE)
            .size(settings)];
        let info = vk::PipelineLayoutCreateInfo::default()
            .set_layouts(&set_layouts)
            .push_constant_ranges(&ranges);
        // SAFETY: as above; the set layout is of this device.
        let layout = unsafe { card.device.create_pipeline_layout(&info, None)? };
        card.keep(Object::PipelineLayout(layout));

        let pipeline = pipeline(card, &words, layout)?;
        card.keep(Object::Pipeline(pipeline));

        let sizes = [vk::DescriptorPoolSize::default()
            .ty(vk::DescriptorType::STORAGE_BUFFER)
            .descriptor_count(places * N as u32)];
        let info = vk::DescriptorPoolCreateInfo::default()
            .max_sets(places)
            .pool_sizes(&sizes);
        // SAFETY: as above.
        let pool = unsafe { card.device.create_descriptor_pool(&info, None)? };
        card.keep(Object::DescriptorPool(pool));

        let set_layouts = vec![set_layout; buffers.len()];
        let info = vk::DescriptorSetAllocateInfo::default()
            .descriptor_pool(pool)
            .set_layouts(&set_layouts);
        // SAFETY: as above; only this thread knows the pool.
        let sets = unsafe { card.device.allocate_descriptor_sets(&info)? };
        for (set, buffers) in sets.iter().zip(buffers) {
            let buffers = buffers.map(|buffer| {
                [vk::DescriptorBufferInfo::default()
                    .buffer(buffer)
                    .range(vk::WHOLE_SIZE)]
            });
            let writes: [_; N] = std::array::from_fn(|i| {
                vk::WriteDescriptorSet::default()
                    .dst_set(*set)
                    .dst_binding(i as u32)
                    .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                    .buffer_info(&buffers[i])
            });
            // SAFETY: the sets and buffers are of this device, and no commands use the sets yet.
            unsafe { card.device.update_descriptor_sets(&writes, &[]) };
        }
        Ok(Self {
            layout,
            pipeline,
            sets,
        })
    }

    /// Records the shader for one place.
    ///
    /// # Safety
    ///
    /// `commands` are being recorded, on the card this pass was made on. `settings` has the size that was
    /// given to `new`.
    pub(crate) unsafe fn record(
        &self,
        card: &Card,
        commands: vk::CommandBuffer,
        place: usize,
        settings: &[u8],
        groups: u32,
    ) {
        let compute = vk::PipelineBindPoint::COMPUTE;
        let device = &card.device;
        // SAFETY: the pipeline, its layout and the sets were made for each other; the caller answers for
        // the rest.
        unsafe {
            device.cmd_bind_pipeline(commands, compute, self.pipeline);
            let sets = [self.sets[place]];
            device.cmd_bind_descriptor_sets(commands, compute, self.layout, 0, &sets, &[]);
            let stage = vk::ShaderStageFlags::COMPUTE;
            device.cmd_push_constants(commands, self.layout, stage, 0, settings);
            device.cmd_dispatch(commands, groups, 1, 1);
        }
    }
}

fn pipeline(card: &Card, words: &[u32], layout: vk::PipelineLayout) -> Result<vk::Pipeline, Error> {
    let info = vk::ShaderModuleCreateInfo::default().code(words);
    // SAFETY: `words` is the output of naga, which checked the shader at build time.
    let module = unsafe { card.device.create_shader_module(&info, None)? };
    let stage = vk::PipelineShaderStageCreateInfo::default()
        .stage(vk::ShaderStageFlags::COMPUTE)
        .module(module)
        .name(c"main");
    let info = vk::ComputePipelineCreateInfo::default()
        .stage(stage)
        .layout(layout);
    // SAFETY: the module and the layout are of this device. The module is not needed once the pipeline
    // exists.
    unsafe {
        let made = card
            .device
            .create_compute_pipelines(vk::PipelineCache::null(), &[info], None);
        card.device.destroy_shader_module(module, None);
        match made {
            Ok(pipelines) => Ok(pipelines[0]),
            Err((_, error)) => Err(error.into()),
        }
    }
}
