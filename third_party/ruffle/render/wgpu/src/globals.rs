//use super::utils::create_debug_label;
use crate::surface::region::Region;
use bytemuck::{Pod, Zeroable};
use ruffle_render::{matrix3d::Matrix3D, perspective_projection::PerspectiveProjection};
use wgpu::util::DeviceExt;

#[derive(Debug)]
pub struct Globals {
    bind_group: wgpu::BindGroup,
    _buffer: wgpu::Buffer,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct GlobalsUniform {
    global_matrix: [[f32; 4]; 4],
}

impl Globals {
    pub fn new(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        stage: wgpu::Extent3d,
        region: Region,
    ) -> Self {
        let global_matrix = global_matrix(stage, region);

        let temp_label = create_debug_label!("Globals buffer");
        let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: temp_label.as_deref(),
            contents: bytemuck::cast_slice(&[GlobalsUniform { global_matrix }]),
            usage: wgpu::BufferUsages::UNIFORM,
        });

        let bind_group_label = create_debug_label!("Globals bind group");
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: bind_group_label.as_deref(),
            layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: buffer.as_entire_binding(),
            }],
        });

        Self {
            bind_group,
            _buffer: buffer,
        }
    }

    pub fn bind_group(&self) -> &wgpu::BindGroup {
        &self.bind_group
    }
}

/// OpenHero patch: the matrix from stage pixels to the clip space of a target
/// that covers `region` of the stage. For the whole stage it is Ruffle's own.
fn global_matrix(stage: wgpu::Extent3d, region: Region) -> [[f32; 4]; 4] {
    // TODO: Currently, only the fixed default (Default::default) PerspectiveProjection is globally used for all objects.
    // Should support .transform.perspectiveProjection of each display object.
    // The global_matrix should be renamed/devided when supporting them.

    // film coordinates <= camera coordinates <= world coordinates <= model coordinates
    //                  ^ projection_matrix   ^ view_matrix        ^ model matrix
    //                  <==================================>
    //                             global_matrix
    //                   := projection_matrix x view_matrix

    let vw = stage.width as f32 / 2.0;
    let vh = stage.height as f32 / 2.0;

    // TODO: This matrix needs verification. Is it properly scaling?
    let view_matrix = Matrix3D {
        #[rustfmt::skip]
        raw_data: [
            (1.0 / vw), 0.0, 0.0, 0.0,
            0.0, (-1.0 / vh), 0.0, 0.0,
            0.0, 0.0, (1.0 / vw), 0.0,
            -1.0, 1.0, 0.0, 1.0,
        ],
    };

    let projection_matrix = {
        // TODO: Consider PerspectiveProjection.projectionCenter.

        let perspective_projection = PerspectiveProjection::default();

        let perspective_projection_matrix = perspective_projection.to_matrix3d(2.0);

        let move_origin_matrix = {
            // AS3 places Viewpoint at (0, 0, -focalLength) in its coordination system.
            // Move Viewpoint to the origin (0, 0, 0) in order to have the projection work.
            let focal_length = perspective_projection.focal_length(2.0);
            Matrix3D::translate(0.0, 0.0, focal_length)
        };

        perspective_projection_matrix.multiply(&move_origin_matrix)
    };

    let global_matrix = projection_matrix.multiply(&view_matrix);

    let mut raw_data = global_matrix.raw_data;
    if region != Region::whole(stage) {
        move_to_region(&mut raw_data, stage, region);
    }
    bytemuck::cast(raw_data)
}

/// OpenHero patch: changes a matrix that fills the clip space with the whole
/// stage into one that fills it with `region`.
///
/// The change is made in clip space, after the projection. A point with depth
/// or perspective therefore lands on the same stage pixel as before.
fn move_to_region(raw_data: &mut [f32; 16], stage: wgpu::Extent3d, region: Region) {
    let scale_x = f64::from(stage.width) / f64::from(region.width);
    let scale_y = f64::from(stage.height) / f64::from(region.height);
    // The middle of the stage is 0 in clip space. These say where it goes.
    let middle_x =
        (f64::from(stage.width) - 2.0 * f64::from(region.x)) / f64::from(region.width) - 1.0;
    let middle_y =
        1.0 - (f64::from(stage.height) - 2.0 * f64::from(region.y)) / f64::from(region.height);
    for column in raw_data.as_chunks_mut::<4>().0 {
        let [x, y, _, w] = (*column).map(f64::from);
        column[0] = (x * scale_x + w * middle_x) as f32;
        column[1] = (y * scale_y + w * middle_y) as f32;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where the pixel of the target lies that a stage point is drawn to.
    fn target_pixel(matrix: [[f32; 4]; 4], size: (u32, u32), point: [f32; 3]) -> (f32, f32) {
        let clip = |row: usize| {
            matrix[0][row] * point[0]
                + matrix[1][row] * point[1]
                + matrix[2][row] * point[2]
                + matrix[3][row]
        };
        let (x, y) = (clip(0) / clip(3), clip(1) / clip(3));
        (
            (x + 1.0) / 2.0 * size.0 as f32,
            (1.0 - y) / 2.0 * size.1 as f32,
        )
    }

    #[test]
    fn a_region_only_moves_the_picture() {
        let stage = wgpu::Extent3d {
            width: 3840,
            height: 2160,
            depth_or_array_layers: 1,
        };
        let whole = global_matrix(stage, Region::whole(stage));
        for region in [
            Region {
                x: 3712,
                y: 2064,
                width: 128,
                height: 96,
            },
            Region {
                x: 0,
                y: 16,
                width: 3840,
                height: 64,
            },
            Region {
                x: 1008,
                y: 0,
                width: 1536,
                height: 2160,
            },
        ] {
            let moved = global_matrix(stage, region);
            for point in [
                [0.0, 0.0, 0.0],
                [3840.0, 2160.0, 0.0],
                [3700.25, 2100.5, 0.0],
                [1200.0, 30.0, 0.0],
                [1200.0, 30.0, 700.0],
            ] {
                let (x, y) = target_pixel(whole, (stage.width, stage.height), point);
                let (rx, ry) = target_pixel(moved, (region.width, region.height), point);
                // The GPU places a corner to 1/256 of a pixel.
                assert!((x - region.x as f32 - rx).abs() < 0.004, "{x} {rx}");
                assert!((y - region.y as f32 - ry).abs() < 0.004, "{y} {ry}");
            }
        }
    }
}
