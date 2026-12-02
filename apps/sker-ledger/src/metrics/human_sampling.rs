/// Pure calculation functions for human sampling agreement and Cohen's kappa.
///
/// Matrix formulation between Agent Declaration (ClaimedState) and Human Verdict:
/// Agent claim:
/// - comply
/// - not_triggered_in_logic
///
/// Human verdict:
/// - agree: human agrees with Agent declaration
/// - false_comply: human finds that Agent should have complied or violated, i.e., mismatch.
///
/// For Cohen's kappa between Agent declaration and Human review:
/// Let Agent's assessment be positive (Comply) vs negative (NotTriggered).
/// - When human says `agree`:
///   - If Agent claimed `comply`: human also judges Comply (C, C).
///   - If Agent claimed `not_triggered_in_logic`: human also judges NotTriggered (NT, NT).
/// - When human says `false_comply`:
///   - If Agent claimed `comply`: Agent claimed comply, but human judges it did not comply / should have blocked (C, NT / Non-Comply).
///   - If Agent claimed `not_triggered_in_logic`: Agent claimed not triggered, but human judges rule was triggered (NT, C / Comply).
///
/// Confusion Matrix (rows = Agent, cols = Human):
///                    Human Comply    Human NotTriggered
/// Agent Comply       a (agree)       b (false_comply)
/// Agent NotTriggered c (false_comply) d (agree)
///
/// Total N = a + b + c + d
/// Observed agreement p_o = (a + d) / N = agree_count / N
/// Expected agreement p_e:
/// P(Agent Comply) = (a + b) / N
/// P(Agent NotTriggered) = (c + d) / N
/// P(Human Comply) = (a + c) / N
/// P(Human NotTriggered) = (b + d) / N
/// p_e = P(Agent Comply)*P(Human Comply) + P(Agent NotTriggered)*P(Human NotTriggered)
/// kappa = (p_o - p_e) / (1.0 - p_e)
/// When 1.0 - p_e == 0 (e.g. perfect marginal agreement or degenerate single-category), kappa is None (or 1.0 if p_o == 1.0).
/// Per OpenAPI: null when undefined (zero samples or zero expected-variance denominator).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SampleConfusionCounts {
    pub comply_agree: u64,          // a
    pub comply_false_comply: u64,   // b
    pub not_trig_false_comply: u64, // c
    pub not_trig_agree: u64,        // d
}

impl SampleConfusionCounts {
    pub fn total(&self) -> u64 {
        self.comply_agree
            + self.comply_false_comply
            + self.not_trig_false_comply
            + self.not_trig_agree
    }

    pub fn agree_count(&self) -> u64 {
        self.comply_agree + self.not_trig_agree
    }

    pub fn false_comply_count(&self) -> u64 {
        self.comply_false_comply + self.not_trig_false_comply
    }

    pub fn mismatch_rate(&self) -> Option<f64> {
        let n = self.total();
        if n == 0 {
            None
        } else {
            Some(self.false_comply_count() as f64 / n as f64)
        }
    }

    pub fn cohens_kappa(&self) -> Option<f64> {
        let total = self.total();
        if total == 0 {
            return None;
        }

        let n = total as f64;
        let p_o = self.agree_count() as f64 / n;

        let p_agent_comply = (self.comply_agree + self.comply_false_comply) as f64 / n;
        let p_agent_not_trig = (self.not_trig_false_comply + self.not_trig_agree) as f64 / n;

        let p_human_comply = (self.comply_agree + self.not_trig_false_comply) as f64 / n;
        let p_human_not_trig = (self.comply_false_comply + self.not_trig_agree) as f64 / n;

        let p_e = (p_agent_comply * p_human_comply) + (p_agent_not_trig * p_human_not_trig);

        let denom = 1.0 - p_e;
        if denom.abs() < 1e-12 {
            if (p_o - 1.0).abs() < 1e-12 {
                Some(1.0)
            } else {
                None
            }
        } else {
            let kappa = (p_o - p_e) / denom;
            // Bound to [-1.0, 1.0] to guard against floating point inaccuracies
            Some(kappa.clamp(-1.0, 1.0))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_samples_returns_none() {
        let counts = SampleConfusionCounts::default();
        assert_eq!(counts.total(), 0);
        assert_eq!(counts.mismatch_rate(), None);
        assert_eq!(counts.cohens_kappa(), None);
    }

    #[test]
    fn perfect_agreement_returns_kappa_one() {
        let counts = SampleConfusionCounts {
            comply_agree: 50,
            comply_false_comply: 0,
            not_trig_false_comply: 0,
            not_trig_agree: 50,
        };
        assert_eq!(counts.mismatch_rate(), Some(0.0));
        assert!((counts.cohens_kappa().unwrap() - 1.0).abs() < 1e-6);
    }

    #[test]
    fn complete_disagreement_returns_negative_kappa() {
        let counts = SampleConfusionCounts {
            comply_agree: 0,
            comply_false_comply: 50,
            not_trig_false_comply: 50,
            not_trig_agree: 0,
        };
        assert_eq!(counts.mismatch_rate(), Some(1.0));
        assert!((counts.cohens_kappa().unwrap() - (-1.0)).abs() < 1e-6);
    }

    #[test]
    fn partial_agreement_calculates_correct_kappa() {
        // Example:
        // comply_agree = 40, comply_false_comply = 10
        // not_trig_false_comply = 5, not_trig_agree = 45
        // total = 100
        // p_o = 85 / 100 = 0.85
        // p_agent_comply = 50 / 100 = 0.50, p_agent_not_trig = 0.50
        // p_human_comply = 45 / 100 = 0.45, p_human_not_trig = 55 / 100 = 0.55
        // p_e = 0.50*0.45 + 0.50*0.55 = 0.225 + 0.275 = 0.50
        // kappa = (0.85 - 0.50) / (1.0 - 0.50) = 0.35 / 0.50 = 0.70
        let counts = SampleConfusionCounts {
            comply_agree: 40,
            comply_false_comply: 10,
            not_trig_false_comply: 5,
            not_trig_agree: 45,
        };
        assert_eq!(counts.mismatch_rate(), Some(0.15));
        assert!((counts.cohens_kappa().unwrap() - 0.70).abs() < 1e-6);
    }
}
