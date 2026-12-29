# Gamification System

The gamification system increases engagement and retention by introducing game-like elements into the learning experience.  
Users earn XP, badges, streaks, and levels through actions that reinforce positive behaviors.

> **Design context:** These mechanics serve the canonical [design principles](design-principles.md) — they should reinforce _making and iterating_, not become the goal. Per principle 5 ("measure creation, not completion"), treat signals like things built, iterations, and shares — not XP/badges — as the primary measure of learning.

---

## Core Concepts

- **XP (Experience Points):** Tracks progress; unlocks levels; quantifies engagement.
- **Badges:** Achievements for specific milestones or challenges.
- **Streaks:** Consecutive days of engagement in a tracked activity.
- **Level:** Derived from total XP; indicates progression tier.

---

## Reward Rules

### Leveling

- **Level up:** +50 XP
- **Lesson completion:** Add varying amounts of XP based on lesson length or difficulty.

### Streaks

- **Daily module completion:** Increment streak count.
- **Streak record achieved:** +50 XP awarded.
- **5-day streak:** +30 XP and award the "Daily-Challenge" badge.

### In Progress / To Be Defined

- **Quiz ≥ X%:** XP reward TBD based on quiz score thresholds.
- **Milestone:** Award "Module Mastery" badge upon completion of all modules.

---

## API

The server decides what an act earns; no endpoint lets a client add XP, a badge or a streak. What there is for K-8
(`/api/user/xp`, `/api/avatar/me`) and for Pathways (`/api/pathways/gamification/me`) is in [api.md](api.md).

---

## UX Notes

- **Toasts:**
  - Toast shown when users unlock the **"Daily-Challenge"** badge after a 5-day streak (with XP awarded).
  - Reminder toast shown around **12 hours** after the last streak activity to encourage daily engagement ("Keep your streak!").
  - Toast shown when a user manually **breaks their streak** (streak reset notification).

- **Cooldowns:**
  - Toasts trigger only once per relevant event to avoid notification spam.

- **Accessibility (a11y):**
  - Toasts should leverage ARIA live regions or equivalent to be announced by screen readers, ensuring accessibility for all users.

- **Offline and Sync Feedback:**
  - Offline streak events are queued locally and synced automatically when the user is back online, ensuring seamless experience and no data loss.

---

## Edge Cases & Considerations

- **Idempotency:**
  - Streak completion events are deduplicated by date before syncing to prevent double awarding of streak XP or badges.

- **Retries & Offline Handling:**
  - Events stored in IndexedDB queue locally when offline.
  - Automatically retried on reconnect via `window` `online` event listener.

- **Multiple Device Sync:**
  - On syncing, server data overwrites local cache, ensuring streaks, XP, and badges stay consistent across devices.

- **Partial/Missing Data Handling:**
  - Loading streak filters data to recent week (since last Sunday).
  - Falls back gracefully if API calls fail or data is missing locally.

- **Streak Maximum:**
  - Current streak count is capped at **30 days** to limit XP inflation or badge spamming.
