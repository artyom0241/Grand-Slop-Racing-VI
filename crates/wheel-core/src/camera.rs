//! Vehicle-local mounts and the transform passed to the VODKA renderer.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    #[default]
    Stock,
    Hood,
    Dashboard,
}

impl View {
    pub const ALL: [Self; 3] = [Self::Stock, Self::Hood, Self::Dashboard];

    pub fn key(self) -> &'static str {
        match self {
            Self::Stock => "stock",
            Self::Hood => "hood",
            Self::Dashboard => "dashboard",
        }
    }
}

pub const SIDE: (f32, f32) = (-2.0, 2.0);
pub const FORWARD: (f32, f32) = (-4.0, 5.0);
pub const HEIGHT: (f32, f32) = (-0.5, 4.0);
pub const PITCH: (f32, f32) = (-30.0, 20.0);
pub const FOV: (f32, f32) = (50.0, 130.0);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mount {
    pub side: f32,
    pub forward: f32,
    pub height: f32,
    pub pitch: f32,
    /// Horizontal field of view at 16:9. The game stores vertical degrees.
    pub fov: f32,
}

pub const HOOD: Mount = Mount { side: 0.0, forward: 1.25, height: 1.05, pitch: -3.0, fov: 92.0 };
pub const DASHBOARD: Mount = Mount { side: -0.31, forward: 0.42, height: 1.03, pitch: -4.0, fov: 95.0 };

impl Mount {
    /// The vehicle and gameplay camera both use right, forward, up and position rows.
    pub fn frame(self, [right, forward, up, origin]: [[f32; 3]; 4]) -> [f32; 13] {
        let (sin, cos) = self.pitch.to_radians().sin_cos();
        let mut out = [0.0; 13];
        for i in 0..3 {
            out[i] = right[i];
            out[3 + i] = forward[i] * cos + up[i] * sin;
            out[6 + i] = up[i] * cos - forward[i] * sin;
            out[9 + i] = origin[i] + right[i] * self.side + forward[i] * self.forward + up[i] * self.height;
        }
        out[12] = (2.0 * ((self.fov.to_radians() * 0.5).tan() * (9.0 / 16.0)).atan()).to_degrees();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mounts_translate_and_rotate_with_the_vehicle_instead_of_using_world_axes() {
        let body = [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [100.0, 200.0, 30.0]];
        let hood = HOOD.frame(body);
        assert_eq!(&hood[..3], &[0.0, 1.0, 0.0]);
        assert_eq!(&hood[9..12], &[98.75, 200.0, 31.05]);
        assert!(hood[3] < -0.99 && hood[5] < 0.0);
        assert!((hood[4] * hood[7] + hood[3] * hood[6] + hood[5] * hood[8]).abs() < 1e-6);
        let dash = DASHBOARD.frame(body);
        assert_eq!(&dash[9..12], &[99.58, 199.69, 31.03]);
        assert!(dash[12] > hood[12]);
    }
}
