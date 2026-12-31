//! personality.rs — Gradual relationship development, frustration accumulation
//! & recovery, and purely comedic/safe mischievous revenge state machine.
//!
//! Safety guarantee: Playful revenge ONLY changes character mood, dialogue, and
//! optional visual gesture toward the active window. It NEVER closes apps,
//! terminates processes, clicks buttons, or interferes with unsaved work.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelationshipStage {
    NewAcquaintance,
    Familiar,
    Comfortable,
    Annoyed,
}

impl RelationshipStage {
    pub fn label(self) -> &'static str {
        match self {
            Self::NewAcquaintance => "New Acquaintance",
            Self::Familiar => "Familiar",
            Self::Comfortable => "Comfortable",
            Self::Annoyed => "Annoyed",
        }
    }

    pub fn prompt_hint(self) -> &'static str {
        match self {
            Self::NewAcquaintance => "new_acquaintance (polite but slightly shy/sarcastic)",
            Self::Familiar => "familiar (relaxed Egyptian casual humor)",
            Self::Comfortable => "comfortable (playful, cheeky, inside-joke friendly)",
            Self::Annoyed => "annoyed (dramatically grumpy, teasing, reluctant to cooperate)",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RelationshipState {
    pub familiarity: f32,         // 0.0 ..= 100.0
    pub trust: f32,               // 0.0 ..= 100.0
    pub playfulness: f32,         // 0.0 ..= 100.0
    pub frustration: f32,         // 0.0 ..= 100.0
    pub curiosity: f32,           // 0.0 ..= 100.0
    pub routine_familiarity: f32, // 0.0 ..= 100.0
    pub patience: f32,            // 0.0 ..= 100.0
    pub confidence: f32,          // 0.0 ..= 100.0
    pub mischievousness: f32,     // 0.0 ..= 100.0
    pub hit_streak: u32,
    pub throw_streak: u32,
    pub revenge_cooldown_ticks: u64,
    pub ignoring_ticks: u64,
}

impl Default for RelationshipState {
    fn default() -> Self {
        Self {
            familiarity: 12.0,
            trust: 45.0,
            playfulness: 35.0,
            frustration: 0.0,
            curiosity: 40.0,
            routine_familiarity: 10.0,
            patience: 60.0,
            confidence: 50.0,
            mischievousness: 45.0,
            hit_streak: 0,
            throw_streak: 0,
            revenge_cooldown_ticks: 0,
            ignoring_ticks: 0,
        }
    }
}

impl RelationshipState {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn stage(&self) -> RelationshipStage {
        if self.frustration >= 60.0 {
            RelationshipStage::Annoyed
        } else if self.familiarity >= 65.0 && self.trust >= 60.0 {
            RelationshipStage::Comfortable
        } else if self.familiarity >= 30.0 {
            RelationshipStage::Familiar
        } else {
            RelationshipStage::NewAcquaintance
        }
    }

    /// True when frustration is high enough that the pet temporarily sulks / ignores.
    pub fn is_ignoring(&self) -> bool {
        self.ignoring_ticks > 0
    }

    /// Call periodically (e.g. once per second = 20 anim ticks) to recover frustration.
    pub fn tick_second(&mut self) {
        if self.frustration > 0.0 {
            self.frustration = (self.frustration - 1.2).max(0.0);
        }
        if self.frustration < 25.0 {
            self.hit_streak = 0;
            self.throw_streak = 0;
        }
        if self.revenge_cooldown_ticks > 0 {
            self.revenge_cooldown_ticks = self.revenge_cooldown_ticks.saturating_sub(1);
        }
        if self.ignoring_ticks > 0 {
            self.ignoring_ticks = self.ignoring_ticks.saturating_sub(1);
        }
    }

    /// User playfully hit / tapped the buddy. Returns the reaction dialogue context
    /// and whether a safe comedic revenge threat should trigger.
    pub fn on_hit(&mut self, revenge_enabled: bool) -> (&'static str, bool) {
        self.hit_streak = self.hit_streak.saturating_add(1);
        self.familiarity = (self.familiarity + 0.6).min(100.0);
        self.playfulness = (self.playfulness + 1.0).min(100.0);
        let inc = 14.0 + (self.hit_streak.min(4) as f32) * 3.0;
        self.frustration = (self.frustration + inc).min(100.0);
        self.trust = (self.trust - 1.2).max(5.0);

        if revenge_enabled && self.frustration >= 72.0 && self.revenge_cooldown_ticks == 0 {
            self.revenge_cooldown_ticks = 90; // 90s cooldown before next comedic threat
            self.ignoring_ticks = 14;         // sulk for 14s
            return ("revenge", true);
        }
        if self.frustration >= 58.0 {
            self.ignoring_ticks = 8;
            ("annoyed", false)
        } else {
            ("hit", false)
        }
    }

    /// User carried and gently set down the buddy.
    pub fn on_carry_drop(&mut self, hard_throw: bool, revenge_enabled: bool) -> (&'static str, bool) {
        self.familiarity = (self.familiarity + 0.8).min(100.0);
        if hard_throw {
            self.throw_streak = self.throw_streak.saturating_add(1);
            self.frustration = (self.frustration + 18.0).min(100.0);
            self.trust = (self.trust - 1.5).max(5.0);
            if revenge_enabled && self.frustration >= 70.0 && self.revenge_cooldown_ticks == 0 {
                self.revenge_cooldown_ticks = 90;
                self.ignoring_ticks = 12;
                return ("revenge", true);
            }
            if self.frustration >= 55.0 {
                return ("annoyed", false);
            }
            ("dropped", false)
        } else {
            self.trust = (self.trust + 0.4).min(100.0);
            self.frustration = (self.frustration - 2.0).max(0.0);
            ("dropped", false)
        }
    }

    /// Positive interaction (e.g. calm idle time, gentle pet, returning to auto mode).
    pub fn on_positive_interaction(&mut self) {
        self.trust = (self.trust + 2.0).min(100.0);
        self.familiarity = (self.familiarity + 1.0).min(100.0);
        self.frustration = (self.frustration - 12.0).max(0.0);
        self.ignoring_ticks = 0;
        self.hit_streak = 0;
        self.throw_streak = 0;
    }

    /// User corrected or edited a learned preference.
    pub fn on_preference_correction(&mut self) {
        self.curiosity = (self.curiosity + 2.5).min(100.0);
        self.trust = (self.trust + 1.5).min(100.0);
        self.familiarity = (self.familiarity + 1.0).min(100.0);
    }

    /// Repeated routine activity observed.
    pub fn on_routine_activity(&mut self) {
        self.routine_familiarity = (self.routine_familiarity + 0.8).min(100.0);
        self.familiarity = (self.familiarity + 0.3).min(100.0);
    }

    /// Extended user inactivity observed.
    pub fn on_ignored(&mut self) {
        self.frustration = (self.frustration + 2.0).min(100.0);
        self.curiosity = (self.curiosity - 0.5).max(10.0);
    }

    pub fn format_status(&self) -> String {
        let mut s = format!(
            "Stage: {}\n\
             Familiarity: {:.0} / 100\n\
             Trust: {:.0} / 100\n\
             Playfulness: {:.0} / 100\n\
             Frustration: {:.0} / 100\n\
             Curiosity: {:.0} / 100\n\
             Patience: {:.0} / 100\n\
             Confidence: {:.0} / 100\n\
             Mischievousness: {:.0} / 100\n\
             Routine Familiarity: {:.0} / 100\n",
            self.stage().label(),
            self.familiarity,
            self.trust,
            self.playfulness,
            self.frustration,
            self.curiosity,
            self.patience,
            self.confidence,
            self.mischievousness,
            self.routine_familiarity
        );
        if self.is_ignoring() {
            s.push_str(&format!("\nMood note: Temporarily sulking ({}s left)\n", self.ignoring_ticks));
        }
        s
    }

    pub fn prompt_summary(&self) -> String {
        format!(
            "stage={}, frustration={:.0}, trust={:.0}, playfulness={:.0}, patience={:.0}, mischievous={:.0}",
            self.stage().prompt_hint(),
            self.frustration,
            self.trust,
            self.playfulness,
            self.patience,
            self.mischievousness
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_frustration_revenge_and_recovery() {
        let mut r = RelationshipState::default();
        assert_eq!(r.stage(), RelationshipStage::NewAcquaintance);

        let mut triggered_revenge = false;
        for _ in 0..5 {
            let (_ctx, rev) = r.on_hit(true);
            if rev {
                triggered_revenge = true;
            }
        }
        assert!(triggered_revenge);
        assert_eq!(r.stage(), RelationshipStage::Annoyed);
        assert!(r.is_ignoring());

        // Recovery over time brings frustration back down
        for _ in 0..80 {
            r.tick_second();
        }
        assert!(r.frustration < 10.0);
        assert!(!r.is_ignoring());
    }

    #[test]
    fn test_revenge_disabled_never_triggers() {
        let mut r = RelationshipState::default();
        for _ in 0..8 {
            let (_ctx, rev) = r.on_hit(false);
            assert!(!rev);
        }
        assert_eq!(r.stage(), RelationshipStage::Annoyed);
    }

    #[test]
    fn test_positive_interaction_restores_mood() {
        let mut r = RelationshipState::default();
        r.frustration = 65.0;
        r.ignoring_ticks = 10;
        r.on_positive_interaction();
        assert!(r.frustration < 60.0);
        assert!(!r.is_ignoring());
    }
}
