//! Optional wgpu compute grading pipeline with deterministic CPU fallback.
//! No `unsafe` is used; buffer uploads/downloads go through safe wgpu mapping APIs.

use crate::color::{RgbaImage, apply_grade_rgba};
use crate::model::ColorGrade;
use std::sync::mpsc;

const WORKGROUP_SIZE: u32 = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GradeBackend {
    Gpu,
    CpuFallback,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GradeResult {
    pub image: RgbaImage,
    pub backend: GradeBackend,
    pub adapter: Option<String>,
}

#[derive(Debug)]
pub struct GpuGrader {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::ComputePipeline,
    adapter_name: String,
}

impl GpuGrader {
    /// Requests a high-performance adapter and compiles the grading shader. Returns `None` when
    /// no graphics adapter is available (headless CI, missing drivers) so callers can fall back to CPU.
    #[must_use]
    pub fn new() -> Option<Self> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
        }))?;
        let info = adapter.get_info();
        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("prismlab-gpu-grader"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::downlevel_defaults(),
                memory_hints: wgpu::MemoryHints::Performance,
            },
            None,
        ))
        .ok()?;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("prismlab-grade-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("grade.wgsl").into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("prismlab-grade-pipeline"),
            layout: None,
            module: &shader,
            entry_point: Some("main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            cache: None,
        });
        Some(Self {
            device,
            queue,
            pipeline,
            adapter_name: format!("{} ({:?})", info.name, info.backend),
        })
    }

    #[must_use]
    pub fn adapter_name(&self) -> &str {
        &self.adapter_name
    }

    /// Runs grading on the GPU. Returns `None` on validation/mapping failure so callers can fall back.
    pub fn grade(&self, image: &RgbaImage, grade: &ColorGrade) -> Option<RgbaImage> {
        let pixels = image.data.len() / 4;
        if pixels == 0 || image.data.len() % 4 != 0 {
            return None;
        }
        let byte_len = (pixels * 4) as u64;
        let pixel_count = u32::try_from(pixels).ok()?;

        let input = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("prismlab-grade-input"),
            size: byte_len,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&input, 0, &image.data);

        let output = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("prismlab-grade-output"),
            size: byte_len,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("prismlab-grade-staging"),
            size: byte_len,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let mut params = [0_u8; 32];
        let values = [
            grade.lift,
            grade.gamma,
            grade.gain,
            grade.offset,
            grade.contrast,
            grade.saturation,
            0.0,
            0.0,
        ];
        for (i, v) in values.iter().enumerate() {
            params[i * 4..i * 4 + 4].copy_from_slice(&v.to_ne_bytes());
        }
        let uniforms = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("prismlab-grade-params"),
            size: params.len() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&uniforms, 0, &params);

        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("prismlab-grade-bind-group"),
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniforms.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: input.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: output.as_entire_binding(),
                },
            ],
        });

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("prismlab-grade-encoder"),
            });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("prismlab-grade-pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.dispatch_workgroups(pixel_count.div_ceil(WORKGROUP_SIZE), 1, 1);
        }
        encoder.copy_buffer_to_buffer(&output, 0, &staging, 0, byte_len);
        self.queue.submit(Some(encoder.finish()));

        let slice = staging.slice(..);
        let (tx, rx) = mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        let _ = self.device.poll(wgpu::Maintain::Wait);
        rx.recv().ok()?.ok()?;
        let data = slice.get_mapped_range();
        let bytes = data.to_vec();
        drop(data);
        staging.unmap();
        RgbaImage::from_rgba(image.width, image.height, bytes).ok()
    }
}

/// Grades an image on the GPU when available, otherwise on the CPU. The fallback is lossless-identical
/// to [`apply_grade_rgba`] and is always safe on machines without a graphics adapter.
#[must_use]
pub fn grade_with_fallback(
    image: &RgbaImage,
    grade: &ColorGrade,
    gpu: Option<&GpuGrader>,
) -> GradeResult {
    if let Some(grader) = gpu
        && let Some(rendered) = grader.grade(image, grade)
    {
        return GradeResult {
            image: rendered,
            backend: GradeBackend::Gpu,
            adapter: Some(grader.adapter_name().to_owned()),
        };
    }
    GradeResult {
        image: apply_grade_rgba(image, grade),
        backend: GradeBackend::CpuFallback,
        adapter: None,
    }
}
