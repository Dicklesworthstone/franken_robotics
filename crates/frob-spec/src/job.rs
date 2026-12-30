//! A job that lasts longer than any run: whether its energy and its time suffice, judged by the rates of a run.

/// What a mission says about the whole job.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Job {
    pub duration_s: Option<f64>,
    pub distance_m: Option<f64>,
    /// Electronics, over the whole job.
    pub idle_w: f64,
    /// Rolling resistance over weight, for a run whose wheels roll without any.
    pub rolling_loss: f64,
}

/// What a run of the robot showed: up to its goal if it got there, and if not then all of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rates {
    pub seconds: f64,
    pub gone_m: f64,
    /// Out of the battery, with what it lost itself and without the electronics.
    pub drawn_j: f64,
    pub weight_n: f64,
    /// What the robot takes to stand still. `None` if nobody measured it.
    pub standing_w: Option<f64>,
}

impl Job {
    /// The energy that the whole job takes, in joules. `None` if the run gives no rate for it: a job with neither a duration
    /// nor a distance, a distance for a robot that did not move, and a rest at a power that nobody measured.
    #[must_use]
    pub fn energy_j(&self, run: &Rates) -> Option<f64> {
        let speed = run.gone_m / run.seconds;
        let drives = speed.is_finite() && speed > 0.;
        let Some(distance) = self.distance_m else {
            let duration = self.duration_s?;
            let rolled = if drives { speed * duration } else { 0. };
            let power = run.drawn_j / run.seconds + self.idle_w;
            return Some(power * duration + self.rolling_loss * run.weight_n * rolled)
                .filter(|e| e.is_finite());
        };
        if !drives {
            return None;
        }
        let driving_s = distance / speed;
        let duration = self.duration_s.unwrap_or(driving_s);
        let rest_s = (duration - driving_s).max(0.);
        let rest_j = if rest_s > 0. {
            run.standing_w? * rest_s
        } else {
            0.
        };
        Some(
            run.drawn_j / run.gone_m * distance
                + rest_j
                + self.idle_w * duration
                + self.rolling_loss * run.weight_n * distance,
        )
    }

    /// How far the robot comes in the time of the job over how far it has to come. `None` if the mission does not state both.
    #[must_use]
    pub fn time_ratio(&self, run: &Rates) -> Option<f64> {
        let (duration, distance) = (self.duration_s?, self.distance_m?);
        Some(run.gone_m / run.seconds * duration / distance).filter(|r| r.is_finite())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 0.5 m/s at 20 W; 100 N heavy.
    const RUN: Rates = Rates {
        seconds: 4.,
        gone_m: 2.,
        drawn_j: 80.,
        weight_n: 100.,
        standing_w: Some(3.),
    };

    #[test]
    fn energy_is_the_sum_worked_out_by_hand() {
        let hour = Job {
            duration_s: Some(3600.),
            ..Job::default()
        };
        assert_eq!(hour.energy_j(&RUN), Some(20. * 3600.));
        let with_electronics = Job { idle_w: 5., ..hour };
        assert_eq!(with_electronics.energy_j(&RUN), Some(25. * 3600.));
        // 1800 m at a loss of 1 N.
        let on_carpet = Job {
            rolling_loss: 0.01,
            ..hour
        };
        assert_eq!(on_carpet.energy_j(&RUN), Some(20. * 3600. + 1800.));
        // 40 J per metre over 900 m take 1800 s. The other 1800 s it stands.
        let errand = Job {
            distance_m: Some(900.),
            ..with_electronics
        };
        assert_eq!(
            errand.energy_j(&RUN),
            Some(36_000. + 3. * 1800. + 5. * 3600.)
        );
        let distance_only = Job {
            duration_s: None,
            ..errand
        };
        assert_eq!(distance_only.energy_j(&RUN), Some(36_000. + 5. * 1800.));
    }

    #[test]
    fn what_a_run_does_not_show_is_not_made_up() {
        let still = Rates { gone_m: 0., ..RUN };
        let away = Job {
            distance_m: Some(10.),
            ..Job::default()
        };
        assert_eq!(away.energy_j(&still), None);
        assert_eq!(Job::default().energy_j(&RUN), None);
        let unmeasured = Rates {
            standing_w: None,
            ..RUN
        };
        assert_eq!(away.energy_j(&unmeasured), Some(400.), "it never rests");
        let with_rest = Job {
            duration_s: Some(60.),
            ..away
        };
        assert_eq!(with_rest.energy_j(&unmeasured), None);
        let shift = Job {
            duration_s: Some(60.),
            ..Job::default()
        };
        // A robot that stands for a minute rolls nowhere.
        assert_eq!(
            Job {
                rolling_loss: 0.1,
                ..shift
            }
            .energy_j(&still),
            Some(1200.)
        );
    }

    #[test]
    fn time_suffices_if_the_mean_speed_covers_the_distance() {
        let job = |duration, distance| Job {
            duration_s: Some(duration),
            distance_m: Some(distance),
            ..Job::default()
        };
        assert_eq!(job(100., 50.).time_ratio(&RUN), Some(1.));
        assert_eq!(job(100., 100.).time_ratio(&RUN), Some(0.5));
        assert_eq!(Job::default().time_ratio(&RUN), None);
    }
}
