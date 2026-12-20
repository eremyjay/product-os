//! Environment trait and CartPole implementation for RL testing.

/// Reinforcement learning environment interface.
pub trait Environment: Send {
    /// Reset the environment and return the initial observation.
    fn reset(&mut self) -> Vec<f32>;

    /// Take a step with the given action. Returns (observation, reward, done).
    fn step(&mut self, action: usize) -> (Vec<f32>, f64, bool);

    /// Number of discrete actions.
    fn action_space(&self) -> usize;

    /// Observation vector dimension.
    fn observation_space(&self) -> usize;
}

/// Simple CartPole environment for testing.
/// State: [cart_pos, cart_vel, pole_angle, pole_angular_vel]
pub struct CartPole {
    state: [f64; 4],
}

impl Default for CartPole {
    fn default() -> Self {
        Self {
            state: [0.0, 0.0, 0.0, 0.0],
        }
    }
}

impl CartPole {
    /// Create a new CartPole environment.
    pub fn new() -> Self {
        Self::default()
    }
}

impl Environment for CartPole {
    fn reset(&mut self) -> Vec<f32> {
        self.state = [0.0, 0.0, 0.0, 0.0];
        self.state.iter().map(|&x| x as f32).collect()
    }

    fn step(&mut self, action: usize) -> (Vec<f32>, f64, bool) {
        let force = if action == 1 { 10.0 } else { -10.0 };
        let (x, x_dot, theta, theta_dot) =
            (self.state[0], self.state[1], self.state[2], self.state[3]);
        let g = 9.8;
        let m_cart = 1.0;
        let m_pole = 0.1;
        let length = 0.5;
        let total_mass = m_cart + m_pole;

        let costheta = theta.cos();
        let sintheta = theta.sin();
        let temp = (force + m_pole * length * theta_dot * theta_dot * sintheta) / total_mass;
        let thetaacc = (g * sintheta - costheta * temp)
            / (length * (4.0 / 3.0 - m_pole * costheta * costheta / total_mass));
        let xacc = temp - m_pole * length * thetaacc * costheta / total_mass;

        self.state[0] = x + 0.02 * x_dot;
        self.state[1] = x_dot + 0.02 * xacc;
        self.state[2] = theta + 0.02 * theta_dot;
        self.state[3] = theta_dot + 0.02 * thetaacc;

        let reward = 1.0;
        let done = self.state[0].abs() > 2.4 || self.state[2].abs() > 0.21;

        (self.state.iter().map(|&x| x as f32).collect(), reward, done)
    }

    fn action_space(&self) -> usize {
        2
    }

    fn observation_space(&self) -> usize {
        4
    }
}
