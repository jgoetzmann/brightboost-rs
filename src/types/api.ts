// What the server answers, by endpoint: a 2xx, not a refusal. A test writes this file from the types of the server's
// handlers and fails when it is out of date (crates/server/src/types.rs): do not edit it here.
// Free JSON is `unknown`. `?` is a key that may be missing, `null` one that is there without a value.

export interface Answers {
  "GET /health": Health;
  "GET /api/ready": Readiness;
  "POST /api/signup/teacher": SignedIn;
  "POST /api/login": SignedIn;
  "POST /api/auth/lookup-code": LookedUpCode;
  "POST /api/auth/register-pathways": SignedInToCohort;
  "POST /api/auth/pathways-code-login": SignedInToCohort;
  "GET /api/auth/cohort-roster/:code": CohortRoster;
  "POST /api/auth/home-access/invite": HomeAccessInvite;
  "GET /api/auth/home-access/invite/:token": HomeAccessInvite;
  "POST /api/auth/home-access/accept": Done;
  "POST /api/forgot-password": Message;
  "POST /api/reset-password": Message;
  "GET /api/classes/by-code/:code": ClassRoster;
  "POST /api/auth/class-login": SignedInToClass;
  "GET /api/donations/progress": DonationProgress;
  "GET /context": ContextSignals;
  "GET /api/modules": Array<ListedModule>;
  "GET /api/module/:slug": Module;
  "GET /api/progress/reedlight/journal": ReedlightJournal;
  "GET /api/progress": Array<OwnProgress>;
  "GET /api/get-progress": ProgressWithUser;
  "POST /api/progress/complete-activity": CompletedActivity | FinishedStudio;
  "GET /api/progress/:studentId": ModuleProgress;
  "POST /api/progress/checkpoint": SavedCheckpoint;
  "GET /api/game/personal-bests": PersonalBests;
  "GET /api/avatar/specialty-status": SpecialtyStatus;
  "GET /api/user/xp": OwnXp;
  "GET /api/avatar/me": OwnAvatar;
  "POST /api/avatar/select-archetype": ChosenSpecialty;
  "GET /api/profile": OwnProfile;
  "GET /api/users/:id": UserProfile;
  "POST /api/edit-profile": ProfileEdited;
  "POST /api/user/avatar/upload": AvatarChanged;
  "PATCH /api/user/avatar": AvatarChanged;
  "DELETE /api/user/avatar": AvatarChanged;
  "GET /api/teacher/courses": Array<TeacherCourse>;
  "POST /api/teacher/courses": NewCourse;
  "GET /api/teacher/courses/:courseId": CourseDetail;
  "GET /api/teacher/courses/:courseId/attention": CourseAttention;
  "PUT /api/teacher/courses/:courseId": RenamedCourse;
  "DELETE /api/teacher/courses/:courseId": Message;
  "POST /api/student/join-course": JoinedCourse;
  "GET /api/student/courses": Array<StudentCourse>;
  "POST /api/teacher/courses/:courseId/add-students": AddedStudents;
  "POST /api/teacher/courses/:courseId/setup-icons": UpdatedIcons;
  "GET /api/teacher/courses/:courseId/login-cards": LoginCards;
  "GET /api/module-catalog/families": Array<ModuleFamily>;
  "GET /api/module-catalog/variants":
    | Array<PlayableModuleVariant>
    | Array<ModuleVariant>;
  "PUT /api/teacher/courses/:courseId/band": CourseBand;
  "GET /api/teacher/courses/:courseId/module-assignments": CourseModuleAssignments;
  "POST /api/teacher/courses/:courseId/module-assignments": ModuleAssignment;
  "POST /api/teacher/courses/:courseId/module-assignments/:assignmentId/move": Moved;
  "PUT /api/teacher/courses/:courseId/module-assignments/:assignmentId": ModuleAssignment;
  "DELETE /api/teacher/courses/:courseId/module-assignments/:assignmentId": Deleted;
  "GET /api/student/assigned-modules": Array<ClassModules>;
  "POST /api/pathways/cohorts": Cohort;
  "GET /api/pathways/cohorts": Array<ListedCohort>;
  "GET /api/pathways/cohorts/:id": CohortDetail;
  "GET /api/pathways/facilitator/cohort/:id/progress": CohortProgress;
  "GET /api/pathways/enroll/preview": ConsentPreview;
  "POST /api/pathways/enroll": EnrollmentConfirmed;
  "GET /api/pathways/student/invitations": Invitations;
  "POST /api/pathways/student/invitations/:id/accept": InvitationAccepted;
  "POST /api/pathways/student/invitations/:id/decline": InvitationDeclined;
  "GET /api/pathways/student/home": PathwaysHome;
  "POST /api/pathways/student/milestones": Milestone;
  "GET /api/pathways/student/milestones": Array<Milestone>;
  "PATCH /api/pathways/student/milestones/section": WithRewards<Milestone>;
  "POST /api/pathways/student/milestones/homework": WithRewards<Milestone>;
  "POST /api/pathways/student/labs/attempt": WithRewards<LabAttempt>;
  "GET /api/pathways/student/labs": Array<LabAttempt>;
  "GET /api/pathways/gamification/me": GamificationState;
  "GET /api/pathways/gamification/me/badges": Array<CatalogBadge>;
  "GET /api/pathways/gamification/me/daily-goals":
    | DailyGoals
    | DailyGoalsWithoutDatabase;
  "GET /api/pathways/gamification/me/level": OwnLevel;
  "GET /api/pathways/gamification/me/events": Array<XpEvent>;
  "POST /api/pathways/gamification/me/activity":
    | StreakActivity
    | StreakWithoutDatabase;
  "GET /api/pathways/challenges": ChallengeProgress;
  "POST /api/pathways/challenges/:slug/submit": FlagChecked | FlagCaptured;
  "POST /api/pathways/challenges/:slug/hint": ChallengeHint;
  "GET /api/pathways/teams/me": OwnTeam;
  "GET /api/pathways/onboarding/me": Onboarding;
  "PATCH /api/pathways/onboarding/me": OnboardingChanged;
  "POST /api/pathways/glossary/view": TermViewed;
  "GET /api/pathways/glossary/me/stats": GlossaryStats;
  "PUT /api/pathways/facilitator/cohorts/:id": Cohort;
  "POST /api/pathways/facilitator/cohorts/:id/start": Cohort;
  "POST /api/pathways/facilitator/cohorts/:id/pause": Cohort;
  "POST /api/pathways/facilitator/cohorts/:id/end": Cohort;
  "POST /api/pathways/facilitator/cohorts/:id/archive": Cohort;
  "POST /api/pathways/facilitator/cohorts/:id/regenerate-code": JoinCode;
  "POST /api/pathways/facilitator/cohorts/:id/notes": unknown;
  "POST /api/pathways/facilitator/cohorts/:id/learners": Invited;
  "GET /api/pathways/facilitator/learners": Array<ListedLearner>;
  "GET /api/pathways/facilitator/learners/:userId": LearnerDetail;
  "GET /api/pathways/facilitator/cohorts/:id/gamification": GamificationSummary;
  "GET /api/pathways/facilitator/cohorts/:id/challenges": CohortChallenges;
  "GET /api/pathways/facilitator/learners/:userId/gamification": LearnerGamification;
  "GET /api/pathways/facilitator/tracks": Record<string, TrackUsage>;
  "GET /api/pathways/facilitator/reports/weekly": WeeklyReport;
  "GET /api/pathways/facilitator/reports/cohort/:id": CohortReport;
  "GET /api/pathways/facilitator/reports/outcomes": OutcomesReport;
  "GET /api/pathways/facilitator/reports/engagement": EngagementReport;
  "POST /api/teacher/courses/:courseId/assignments": NewAssignment;
  "GET /api/teacher/courses/:courseId/assignments": Array<CourseAssignment>;
  "GET /api/student/assignments": Array<StudentAssignment>;
  "POST /api/pulse": PulseResponse;
  "GET /api/teacher/courses/:courseId/pulse/summary": PulseSummary;
  "GET /api/teacher/prep/:moduleSlug": PrepGuide;
  "PUT /api/teacher/prep/:moduleSlug/checklist": SavedPrepChecklist;
  "GET /api/teacher/prep": Array<PrepModule>;
  "GET /api/teacher/resources": Array<TeacherResource>;
  "GET /api/teacher/resources/:id": TeacherResource;
  "GET /api/teacher/pd-sessions": Array<PdSessionWithReflections>;
  "POST /api/teacher/pd-sessions": PdSession;
  "PUT /api/teacher/pd-sessions/:id": PdSession;
  "DELETE /api/teacher/pd-sessions/:id": Success;
  "GET /api/teacher/pd-sessions/hours": PdHours;
  "GET /api/teacher/pd-reflections": Array<PdReflectionWithSession>;
  "POST /api/teacher/pd-reflections": PdReflection;
  "GET /api/teacher/faculty-board": Array<BoardPost>;
  "POST /api/teacher/faculty-board": BoardPost;
  "POST /api/teacher/faculty-board/:id/reply": BoardPost;
  "GET /api/teacher/courses/:courseId/weekly-evidence": WeeklyEvidence;
  "GET /api/teacher/reports/impact": ImpactReport;
  "GET /api/student/stats": StudentStats;
  "POST /api/feedback": Message;
  "GET /api/teacher/benchmark-templates": Array<ListedBenchmarkTemplate>;
  "POST /api/teacher/courses/:courseId/benchmarks": NewBenchmark;
  "GET /api/teacher/courses/:courseId/benchmarks": Array<CourseBenchmark>;
  "PATCH /api/teacher/courses/:courseId/benchmarks/:id": Done;
  "GET /api/teacher/courses/:courseId/benchmarks/growth": BenchmarkGrowth;
  "GET /api/student/courses/:courseId/benchmarks": Array<StudentBenchmark>;
  "GET /api/student/benchmarks/:assignmentId": BenchmarkQuestions;
  "POST /api/student/benchmarks/:assignmentId/submit": BenchmarkAttempt;
  "POST /api/teacher/courses/:courseId/students/:studentId/home-access/invite": HomeAccessInviteSent;
  "POST /api/auth/home-access/credentials": HomeAccessChanged;
  "POST /api/creations": Creation;
  "PATCH /api/creations/:id": Creation;
  "GET /api/creations": Array<Creation>;
  "GET /api/creations/:id": Creation;
  "POST /api/creations/:id/encourage": Encouragements;
  "GET /api/great-work/machines": MachineShelf;
  "GET /api/great-work/machines/:id": Machine;
  "PUT /api/great-work/machines/:id": Machine;
  "GET /api/experiments": Array<ListedExperiment>;
  "POST /api/experiments": Experiment;
  "PUT /api/experiments/:id": Experiment;
  "GET /api/experiments/:slug/variant": AssignedVariant;
  "POST /api/experiments/:slug/event": Done;
  "GET /api/experiments/:id/results": ExperimentResults;
  "GET /api/admin/metrics": AdminMetrics;
  "GET /": ServiceStatus;
}

export type Ability = {
  id: string;
  name: string;
  archetype: Archetype;
  reqLevel: number;
  config: unknown;
};

export type Account = {
  id: string;
  name: string;
  email: string | null;
  role: string;
  school: string | null;
  subject: string | null;
  bio: string;
  grade: number | null;
  loginIcon: string | null;
  loginPin: string | null;
  preferredLanguage: string | null;
  accountMode: AccountMode;
  homeAccessEnabled: boolean;
  managedByParent: boolean;
  parentEmail: string | null;
  xp: number;
  level: string;
  streak: number;
  avatarUrl: string | null;
  userType: string;
  ageBand: string | null;
  birthYear: number | null;
  createdAt: string;
  updatedAt: string;
};

export type AccountMode =
  | "CLASS_CODE_ONLY"
  | "EMAIL_ONLY"
  | "CLASS_CODE_PLUS_HOME_ACCESS";

export type AccountsByRole = {
  teacher: number;
  student: number;
};

export type Activity = {
  id: string;
  lessonId: string;
  title: string;
  kind: ActivityKind;
  order: number;
  /** A structure has no content, not even the key. */
  content?: string | null;
  unitId: string | null;
};

export type ActivityDay = {
  date: string;
  count: number;
};

export type ActivityKind = "INFO" | "INTERACT";

export type ActivityProgress = {
  status: ProgressStatus;
  timeSpentS: number;
};

export type ActivityWithProgress = {
  userProgress: ActivityProgress | null;
  id: string;
  lessonId: string;
  title: string;
  kind: ActivityKind;
  order: number;
  /** A structure has no content, not even the key. */
  content?: string | null;
  unitId: string | null;
};

export type AddedStudent = {
  id: string;
  name: string;
  icon: string;
};

export type AddedStudents = {
  message: string;
  students: Array<AddedStudent>;
};

export type AdminMetrics = {
  asOf: string;
  totalAccounts: number;
  accountsByRole: AccountsByRole;
  totalClasses: number;
  avgStudentsPerClass: number;
  gamesStarted: number;
  gamesCompleted: number;
  completionRate: number;
  signupsLast7Days: number;
  signupsLast30Days: number;
  activeUsersLast7Days: number;
};

export type Archetype = "AI" | "QUANTUM" | "BIOTECH";

export type AssignedModule = {
  assignmentId: string;
  variantId: string;
  familyKey: string;
  familyTitle: string;
  familyIcon: string;
  band: string;
  title: string;
  subtitle: string | null;
  moduleSlug: string | null;
  contentConfig: unknown | null;
  orderIndex: number;
  dueAt: string | null;
};

export type AssignedVariant = {
  variant: string;
  experimentStatus?: string;
};

export type Avatar = {
  id: string;
  studentId: string;
  stage: AvatarStage;
  archetype: Archetype | null;
  level: number;
  xp: number;
  hp: number;
  energy: number;
  speed: number;
  control: number;
  focus: number;
};

export type AvatarChanged = {
  success: boolean;
  avatarUrl: string | null;
  user: AvatarUser;
};

export type AvatarStage = "GENERAL" | "SPECIALIZED";

export type AvatarUser = {
  id: string;
  name: string;
  email: string | null;
  role: string;
  avatarUrl: string | null;
};

export type AvatarWithAbilities = {
  unlockedAbilities: Array<UnlockedAbility>;
  id: string;
  studentId: string;
  stage: AvatarStage;
  archetype: Archetype | null;
  level: number;
  xp: number;
  hp: number;
  energy: number;
  speed: number;
  control: number;
  focus: number;
};

export type Badge = {
  id: string;
  moduleId: string;
  slug: string;
  name: string;
  criteria: string;
  iconKey: string;
  xpBonus: number;
};

export type BadgeAward = {
  slug: string;
  name: string;
  description: string;
  icon: string;
  award: XpAward;
};

export type BenchmarkAttempt = {
  id: string;
  assignmentId: string;
  studentId: string;
  answers: unknown;
  score: number;
  totalQuestions: number;
  timeSpentS: number;
  createdAt: string;
};

export type BenchmarkGrowth = {
  templateId: string | null;
  templateTitle: string | null;
  preAssignmentId: string | null;
  postAssignmentId: string | null;
  hasPreAssignment: boolean;
  hasPostAssignment: boolean;
  hasPreAttempts: boolean;
  hasPostAttempts: boolean;
  classSummary: BenchmarkGrowthOfClass | null;
  students: Array<BenchmarkGrowthOfStudent>;
  skills: Array<BenchmarkGrowthOfSkill>;
};

export type BenchmarkGrowthOfClass = {
  enrolledCount: number;
  preCompleted: number;
  postCompleted: number;
  avgPrePercent: number | null;
  avgPostPercent: number | null;
  delta: number | null;
};

export type BenchmarkGrowthOfSkill = {
  skillTag: unknown;
  preCorrectRate: number | null;
  postCorrectRate: number | null;
  delta: number | null;
  questionCount: number;
};

export type BenchmarkGrowthOfStudent = {
  id: string;
  name: string;
  preScore: number | null;
  postScore: number | null;
  totalQuestions: number;
  prePercent: number | null;
  postPercent: number | null;
  delta: number | null;
};

export type BenchmarkKind = "PRE" | "POST";

export type BenchmarkQuestions = {
  assignmentId: string;
  kind: BenchmarkKind;
  templateTitle: string;
  questions: Array<Record<string, unknown>>;
};

export type BenchmarkStatus = "OPEN" | "CLOSED";

export type BenchmarkTemplate = {
  id: string;
  title: string;
  gradeRange: string;
  subject: string;
};

export type BoardAuthor = {
  id: string;
  name: string;
};

export type BoardPost = {
  id: string;
  authorId: string;
  moduleSlug: string | null;
  title: string | null;
  content: string;
  isPinned: boolean;
  parentId: string | null;
  createdAt: string;
  updatedAt: string;
  author: BoardAuthor;
  replies?: Array<BoardPost>;
};

export type CatalogBadge = {
  slug: string;
  name: string;
  description: string;
  icon: string;
  xp: number;
  earnedAt: string | null;
};

export type ChallengeHint = {
  hint: string | null;
  hintsUsed: number;
  hintsRemaining: number;
  hintsExhausted?: true;
};

export type ChallengeLearner = {
  userId: string;
  name: string;
  email: string | null;
  totalFlags: number;
  attempts: number;
  byCategory: Record<string, number>;
};

export type ChallengeProgress = {
  totalSolved: number;
  totalAttempts: number;
  solveMap: Record<string, ChallengeSolve>;
  hintsBySlug: Record<string, number>;
};

export type ChallengeSolve = {
  solvedAt: string;
  hintsUsed: number;
};

export type ChosenSpecialty = {
  avatar: AvatarWithAbilities | null;
  upgraded?: boolean;
};

export type ClassLoginStudent = {
  id: string;
  name: string;
  role: string;
  loginIcon: string | null;
  level: string;
  xp: number;
  streak: number;
  avatarUrl: string | null;
  preferredLanguage: string | null;
  homeAccessEnabled: boolean;
};

export type ClassModules = {
  classId: string;
  className: string;
  gradeBand: string;
  modules: Array<AssignedModule>;
};

export type ClassRoster = {
  courseId: string;
  className: string;
  teacherName: string;
  defaultLanguage: string;
  students: Array<ClassRosterStudent>;
};

export type ClassRosterStudent = {
  id: string;
  name: string;
  loginIcon: string;
  hasPin: boolean;
};

export type Cohort = {
  id: string;
  name: string;
  band: string;
  sitePartner: string | null;
  facilitatorId: string;
  startDate: string | null;
  endDate: string | null;
  trackIds: Array<string>;
  joinCode: string;
  description: string | null;
  maxEnrollment: number | null;
  status: string;
  notes: unknown | null;
  createdAt: string;
  updatedAt: string;
};

export type CohortChallenges = {
  totalFlags: number;
  perStudent: Array<ChallengeLearner>;
  mostAttempted: MostAttemptedChallenge | null;
  averageHintsPerSolve: number;
  /** Node leaves it out for a cohort without learners. */
  challengeCatalogSize?: number;
};

export type CohortCounts = {
  enrollments: number;
};

export type CohortDetail = {
  enrollments: Array<CohortEnrollment>;
  pendingInvites: Array<PendingInvite>;
  unconfirmedLegacyCount: number;
  id: string;
  name: string;
  band: string;
  sitePartner: string | null;
  facilitatorId: string;
  startDate: string | null;
  endDate: string | null;
  trackIds: Array<string>;
  joinCode: string;
  description: string | null;
  maxEnrollment: number | null;
  status: string;
  notes: unknown | null;
  createdAt: string;
  updatedAt: string;
};

export type CohortEnrollment = {
  id: string;
  userId: string;
  cohortId: string;
  enrolledAt: string;
  status: string;
  source: string;
  acceptedAt: string;
  revokedAt: string | null;
  invitedById: string | null;
  trackBoundaries: unknown | null;
  user: CohortLearner;
};

export type CohortLearner = {
  id: string;
  name: string | null;
  email: string | null;
  ageBand: string | null;
};

export type CohortName = {
  id: string;
  name: string;
  band: string;
};

export type CohortProgress = {
  cohort: CohortName;
  enrolledCount: number;
  learners: Array<LearnerProgress>;
};

export type CohortRef = {
  id: string;
  name: string;
  status: string;
};

export type CohortReport = {
  cohort: ReportCohort;
  enrolledCount: number;
  completedEnrollments: number;
  moduleStats: Record<string, ModuleStats>;
};

export type CohortRoster = {
  cohortId: string;
  cohortName: string;
  students: Array<CohortRosterStudent>;
};

export type CohortRosterStudent = {
  id: string;
  name: string;
};

export type CompletedActivity = {
  message?: string;
  progress: Progress;
  reward: Reward;
  avatar: Avatar;
  personalBest: PersonalBest | null;
  isNewHighScore: boolean;
  isNewBestStreak: boolean;
};

export type Consent = {
  accepted: boolean;
  /** Listed by the cohort and not shared by the learner. */
  newTracks: Array<string>;
};

export type ConsentPreview = {
  cohort: PreviewCohort;
  tracks: Array<PreviewTrack>;
  enrollment: PreviewEnrollment;
  newSharing: Array<string>;
  canConfirm: boolean;
  reason: string | null;
  version: string;
};

export type ContextSignal = {
  type: string;
  value: number;
  label: string;
  boost: number;
  threshold_dir: string;
  threshold: number;
};

export type ContextSignals = {
  app: string;
  signals: [ContextSignal, ContextSignal, ContextSignal];
};

export type CourseAssignment = {
  id: string;
  title: string;
  description: string | null;
  activityId: string | null;
  dueDate: string;
  status: string;
  enrolledCount: number;
  completedCount: number;
  avgTimeSpentS: number;
  createdAt: string;
};

export type CourseAttention = {
  staleDays: number;
  students: Array<IdleStudent>;
};

export type CourseBand = {
  id: string;
  gradeBand: string;
};

export type CourseBenchmark = {
  id: string;
  kind: BenchmarkKind;
  status: BenchmarkStatus;
  template: BenchmarkTemplate;
  enrolledCount: number;
  completedCount: number;
  avgScore: number | null;
  avgPercent: number | null;
  createdAt: string;
};

export type CourseDetail = {
  id: string;
  name: string;
  joinCode: string;
  gradeBand: string;
  kind: string;
  enrollmentCount: number;
  students: Array<CourseStudent>;
  createdAt: string;
};

export type CourseModuleAssignments = {
  gradeBand: string;
  assignments: Array<ModuleAssignment>;
};

export type CourseStudent = {
  id: string;
  name: string;
  email: string | null;
  enrolledAt: string;
  homeAccessEnabled: boolean;
  canInviteHomeAccess: boolean;
};

export type Creation = {
  id: string;
  courseId: string;
  type: string;
  title: string | null;
  status: CreationStatus;
  encouragements: number;
  authorId: string;
  authorName: string | null;
  createdAt: string;
  updatedAt: string;
  /** Absent, or `null` for content its type does not own. */
  content?: unknown;
};

export type CreationStatus = "IN_PROGRESS" | "SHARED" | "COMPLETE";

export type DailyGoals = {
  id: string;
  userId: string;
  date: string;
  goals: unknown;
  allComplete: boolean;
  bonusAwarded: boolean;
  createdAt: string;
  updatedAt: string;
};

export type DailyGoalsWithoutDatabase = {
  id: string;
  date: string;
  goals: unknown;
  allComplete: boolean;
  bonusAwarded: boolean;
  degraded: boolean;
};

export type Deleted = {
  deleted: boolean;
};

export type DonationProgress = {
  checkoutUrl: string | null;
  additionalCents: number | null;
};

export type Done = {
  ok: boolean;
};

export type EarnedBadge = {
  slug: string;
  name: string;
  description: string;
  icon: string;
  earnedAt: string;
};

export type EditedProfile = {
  id: string;
  name: string;
  email: string | null;
  school?: string;
  subject?: string;
  role: string;
  avatar?: string;
  created_at: string;
};

export type Encouragements = {
  encouragements: number;
};

export type EngagementReport = {
  totalLearners: number;
  activeLast7Days: number;
  activeLast30Days: number;
  dailyActivity: Array<ActivityDay>;
};

export type Enrollment = {
  id: string;
  userId: string;
  cohortId: string;
  enrolledAt: string;
  status: string;
  source: string;
  acceptedAt: string | null;
  revokedAt: string | null;
  invitedById: string | null;
  trackBoundaries: unknown | null;
};

export type EnrollmentConfirmed = {
  enrolled: boolean;
  changed: boolean;
  cohortName: string;
  enrollment: Enrollment;
  preview: ConsentPreview;
};

export type Experiment = {
  id: string;
  slug: string;
  name: string;
  hypothesis: string;
  metric: string;
  status: string;
  trafficSplit: number;
  createdBy: string;
  createdAt: string;
  completedAt: string | null;
  conclusion: string | null;
};

export type ExperimentCounts = {
  assignments: number;
  events: number;
};

export type ExperimentResults = {
  experiment: ExperimentSummary;
  control: ExperimentSide;
  variant: ExperimentSide;
};

export type ExperimentSide = {
  users: number;
  /** How often each happened. */
  events: Record<string, number>;
  avgMetricPerUser: number;
  avgMetricValue: number | null;
};

export type ExperimentSummary = {
  id: string;
  slug: string;
  name: string;
  hypothesis: string;
  metric: string;
  status: string;
  trafficSplit: number;
  conclusion: string | null;
};

export type FinishedStudio = {
  message: string;
  progress: Progress;
  studioSaved: boolean;
  reward: Reward;
};

export type FlagCaptured = {
  correct: boolean;
  message: string;
  xpAwarded: number;
  hintsUsed: number;
  totalAttempts: number;
  gamification: FlagRewards;
};

export type FlagChecked = {
  correct: boolean;
  message: string;
  alreadySolved?: true;
};

export type FlagRewards = {
  award: LevelAward;
  badges: Array<BadgeAward>;
  moduleCompleted: boolean;
};

export type GamificationState = {
  totalXp: number;
  currentLevel: number;
  levelTier: LevelTier;
  xpProgress: XpProgress;
  currentStreak: number;
  longestStreak: number;
  streakFreezesAvailable: number;
  lastActiveDate: string | null;
  badgesEarned: number;
  recentBadges: Array<EarnedBadge>;
  degraded?: true;
};

export type GamificationSummary = {
  enrolled: number;
  avgLevel: number;
  totalXp: number;
  topBadge: TopBadge | null;
  streakBuckets: StreakBuckets;
  dailyGoalRateToday: GoalRate;
  topByXpThisWeek: Array<XpLeader>;
};

export type GlossaryStats = {
  totalViewed: number;
  viewedSlugs: Array<string>;
};

export type GoalRate = {
  complete: number;
  total: number;
};

export type Health = {
  status: string;
  sharedEngine: string;
};

export type HomeAccess = {
  id: string;
  email: string | null;
  homeAccessEnabled: boolean;
  managedByParent: boolean;
  parentEmail: string | null;
  accountMode: AccountMode;
};

export type HomeAccessChanged = {
  ok: boolean;
  user: HomeAccess;
};

export type HomeAccessInvite = {
  studentFirstName: string;
  adultEmail: string;
  expiresAt: string;
};

export type HomeAccessInviteSent = {
  ok: boolean;
  expiresAt: string;
};

export type HomeEnrollment = {
  cohortId: string;
  cohortName: string;
  band: string;
  trackIds: Array<string>;
  sitePartner: string | null;
  consent: Consent;
};

export type IdleStudent = {
  studentId: string;
  studentName: string;
  moduleSlug: string;
  activityId: string;
  lastActiveAt: string;
  daysSinceActive: number;
  inProgressCount: number;
};

export type ImpactReport = {
  totalStudents: number;
  activitiesCompleted: number;
  avgPreScore: number | null;
  avgPostScore: number | null;
  completionByModule: Array<ModuleCompletions>;
  activeStudents7d: number;
  totalTimeSpentMinutes: number;
  progressDistribution: ProgressDistribution;
};

export type InactiveLearner = {
  id: string;
  name: string;
};

export type Invitation = {
  id: string;
  cohortId: string;
  cohortName: string;
  band: string;
  sitePartner: string | null;
  trackIds: Array<string>;
  facilitatorName: string;
  invitedAt: string;
  expiresAt: string;
};

export type InvitationAccepted = {
  accepted: boolean;
  alreadyAccepted: boolean;
  cohortId: string;
};

export type InvitationDeclined = {
  declined: boolean;
};

export type Invitations = {
  invitations: Array<Invitation>;
};

export type Invited = {
  invited: boolean;
};

export type JoinCode = {
  joinCode: string;
};

export type JoinedCohort = {
  id: string;
  name: string;
  band: string;
};

export type JoinedCourse = {
  message: string;
  courseId: string;
  courseName: string;
};

export type LabAttempt = {
  id: string;
  userId: string;
  labSlug: string;
  mode: string | null;
  score: number;
  hintsUsed: number;
  output: unknown | null;
  completedAt: string;
  createdAt: string;
};

export type LearnerDetail = {
  user: LearnerProfile;
  enrollments: Array<LearnerEnrollment>;
  milestones: Array<VisibleMilestone>;
};

export type LearnerEnrollment = {
  id: string;
  userId: string;
  cohortId: string;
  status: string;
  enrolledAt: string;
  acceptedAt: string;
  source: string;
  cohort: CohortRef;
};

export type LearnerGamification = {
  state: LearnerState;
  badges: Array<EarnedBadge>;
  recentEvents: Array<LearnerXpEvent>;
};

export type LearnerProfile = {
  id: string;
  name: string;
  email: string | null;
  ageBand: string | null;
};

export type LearnerProgress = {
  id: string;
  name: string;
  ageBand: string | null;
  milestones: Array<VisibleMilestone>;
  completedCount: number;
  totalModules: number;
  lastActive: string | null;
  onboardingStatus: string;
};

export type LearnerState = {
  userId: string;
  totalXp: number;
  currentLevel: number;
  currentStreak: number;
  longestStreak: number | null;
  levelTier: LevelTier;
  xpProgress: XpProgress;
};

export type LearnerXpEvent = {
  id: string;
  amount: number;
  source: string;
  sourceRefId: string | null;
  createdAt: string;
};

export type Lesson = {
  id: string;
  unitId?: string;
  title: string;
  order: number;
  activities: Array<Activity>;
};

export type LessonWithProgress = {
  id: string;
  unitId?: string;
  title: string;
  order: number;
  activities: Array<ActivityWithProgress>;
};

export type LevelAward = {
  leveledUp: boolean;
  newLevel: number;
  tier: LevelTier;
};

export type LevelTier = {
  tier: string;
  color: string;
};

export type ListedBenchmarkTemplate = {
  id: string;
  title: string;
  gradeRange: string;
  subject: string;
  createdAt: string;
};

export type ListedCohort = {
  _count: CohortCounts;
  id: string;
  name: string;
  band: string;
  sitePartner: string | null;
  facilitatorId: string;
  startDate: string | null;
  endDate: string | null;
  trackIds: Array<string>;
  joinCode: string;
  description: string | null;
  maxEnrollment: number | null;
  status: string;
  notes: unknown | null;
  createdAt: string;
  updatedAt: string;
};

export type ListedExperiment = {
  id: string;
  slug: string;
  name: string;
  hypothesis: string;
  metric: string;
  status: string;
  trafficSplit: number;
  createdBy: string;
  createdAt: string;
  completedAt: string | null;
  conclusion: string | null;
  _count: ExperimentCounts;
};

export type ListedLearner = {
  id: string;
  name: string;
  email: string | null;
  ageBand: string | null;
  cohorts: Array<CohortRef>;
  completedCount: number;
  totalModules: number;
  lastActive: string | null;
  status: string;
};

export type ListedModule = {
  id: string;
  slug: string;
  title: string;
  description: string;
  level: string;
  published: boolean;
};

export type ListedModuleVariant = {
  id: string;
  band: string;
  version: string;
  title: string;
  subtitle: string | null;
  status: string;
};

export type LoginCard = {
  name: string;
  icon: string;
  hasPin: boolean;
};

export type LoginCards = {
  className: string;
  joinCode: string;
  defaultLanguage: string;
  cards: Array<LoginCard>;
};

export type LookedUpCode = {
  type: string;
  id: string;
  name: string;
  band?: string;
};

export type Machine = {
  id: string;
  courseId: string;
  updatedAt: string;
  revision: unknown;
  parentCreationId: unknown;
  content: unknown;
  lastRun: unknown;
};

export type MachineShelf = {
  machines: Array<Machine>;
};

export type Message = {
  message: string;
};

export type Milestone = {
  id: string;
  userId: string;
  trackSlug: string;
  moduleSlug: string;
  status: string;
  score: number | null;
  completedAt: string | null;
  artifacts: unknown | null;
  createdAt: string | null;
  updatedAt: string;
  hookCompleted: boolean;
  readingCompleted: boolean;
  lessonCompleted: boolean;
  practiceCompleted: boolean;
  homeworkSubmitted: boolean;
  homeworkResponse: string | null;
  quizCompleted: boolean;
  quizScore: number | null;
  timeSpentMinutes: number | null;
};

export type Module = {
  id: string;
  slug: string;
  title: string;
  description: string;
  level: string;
  published: boolean;
  units: Array<Unit>;
  badges: Array<Badge>;
};

export type ModuleAssignment = {
  id: string;
  courseId: string;
  moduleVariantId: string;
  orderIndex: number;
  isLocked: boolean;
  dueAt: string | null;
  assignedAt: string;
  moduleVariant?: ModuleVariant;
};

export type ModuleCompletions = {
  module: string;
  completed: number;
};

export type ModuleFamily = {
  id: string;
  key: string;
  title: string;
  iconEmoji: string;
  variants: Array<ListedModuleVariant>;
};

export type ModuleFamilyName = {
  key: string;
  title: string;
  iconEmoji?: string;
};

export type ModuleProgress = {
  module: ModuleWithProgress;
};

export type ModuleStats = {
  completed: number;
  avgScore: number | null;
  /** The completions with a visible score. */
  count: number;
};

export type ModuleVariant = {
  id: string;
  familyId: string;
  band: string;
  version: string;
  title: string;
  subtitle: string | null;
  status: string;
  moduleSlug: string | null;
  contentConfig: unknown | null;
  family: ModuleFamilyName;
};

export type ModuleWithProgress = {
  title: string;
  units: Array<UnitWithProgress>;
};

export type MostAttemptedChallenge = {
  slug: string;
  attempts: number;
};

export type Moved = {
  moved: boolean;
};

export type NewAssignment = {
  id: string;
  title: string;
  description: string | null;
  dueDate: string;
  status: string;
  activityId: string | null;
  courseId: string;
  createdAt: string;
  updatedAt: string;
};

export type NewBenchmark = {
  id: string;
  courseId: string;
  templateId: string;
  kind: BenchmarkKind;
  status: BenchmarkStatus;
  createdAt: string;
};

export type NewCourse = {
  id: string;
  name: string;
  joinCode: string;
  gradeBand: string;
  kind: string;
  enrollmentCount: number;
  createdAt: string;
};

export type Onboarding = {
  userId: string;
  startedAt: string;
  completedAt: string | null;
  avatarChosen: boolean;
  skillsTourViewed: boolean;
  skillsTourSkipped: boolean;
  missionStatement: string | null;
  dailyGoalLevel: string | null;
  avatarSlug: string | null;
  /** Missing in what Node answers without a database. */
  toolboxIntroSeen?: boolean;
  degraded?: true;
};

export type OnboardingChanged = {
  onboarding: Onboarding;
  badgeAwarded: BadgeAward | null;
};

export type OutcomesReport = {
  totalCohorts: number;
  activeCohorts: number;
  endedCohorts: number;
  totalEnrolled: number;
  modulesCompleted: number;
  capstonesProduced: number;
  externalCourseworkStarted: number;
  averageScore: number | null;
  scoredCompletions: number;
};

export type OwnAvatar = {
  avatar: AvatarWithAbilities | null;
};

export type OwnBenchmarkAttempt = {
  id: string;
  score: number;
  totalQuestions: number;
  createdAt: string;
};

export type OwnLevel = {
  currentLevel: number;
  tier: LevelTier;
  totalXp: number;
  xpProgress: XpProgress;
  degraded?: true;
};

export type OwnProfile = {
  id: string;
  name: string;
  email: string | null;
  school?: string;
  subject?: string;
  role: string;
  avatar?: string;
  created_at: string;
  homeAccessEnabled: boolean;
  accountMode: AccountMode;
};

export type OwnProgress = {
  id: string;
  studentId: string;
  moduleSlug: string;
  lessonId: string | null;
  activityId: string;
  status: ProgressStatus;
  timeSpentS: number;
  updatedAt: string;
};

export type OwnTeam = {
  team: null;
};

export type OwnXp = {
  currentXp: number;
};

export type PathwaysHome = {
  user: PathwaysUser | null;
  enrollments: Array<HomeEnrollment>;
  milestones: Array<Milestone>;
  recentActivity: Array<Milestone>;
  degraded?: true;
};

export type PathwaysUser = {
  name: string;
  ageBand: string | null;
  userType: string;
};

export type PdHours = {
  totalMinutes: number;
  totalHours: number;
  sessionCount: number;
};

export type PdReflection = {
  id: string;
  teacherId: string;
  pdSessionId: string;
  moduleSlug: string | null;
  whatWorked: string | null;
  whatToChange: string | null;
  studentObservations: string | null;
  createdAt: string;
  updatedAt: string;
};

export type PdReflectionSession = {
  topic: string;
  date: string;
};

export type PdReflectionWithSession = {
  pdSession: PdReflectionSession;
  id: string;
  teacherId: string;
  pdSessionId: string;
  moduleSlug: string | null;
  whatWorked: string | null;
  whatToChange: string | null;
  studentObservations: string | null;
  createdAt: string;
  updatedAt: string;
};

export type PdSession = {
  id: string;
  teacherId: string;
  date: string;
  durationMinutes: number;
  topic: string;
  facilitator: string | null;
  notes: string | null;
  actionItems: unknown | null;
  relatedModuleSlugs: unknown | null;
  isTemplate: boolean;
  createdAt: string;
  updatedAt: string;
};

export type PdSessionWithReflections = {
  reflections: Array<PdReflection>;
  id: string;
  teacherId: string;
  date: string;
  durationMinutes: number;
  topic: string;
  facilitator: string | null;
  notes: string | null;
  actionItems: unknown | null;
  relatedModuleSlugs: unknown | null;
  isTemplate: boolean;
  createdAt: string;
  updatedAt: string;
};

export type PendingInvite = {
  id: string;
  email: string;
  status: string;
  expiresAt: string;
  createdAt: string;
};

export type PersonalBest = {
  id: string;
  studentId: string;
  gameKey: string;
  bestScore: number;
  lastScore: number;
  bestStreak: number;
  bestRoundsCompleted: number;
  playCount: number;
  firstPlayedAt: string;
  lastPlayedAt: string;
  meta: unknown | null;
};

export type PersonalBests = {
  bests: Array<PersonalBest>;
};

export type PlayableModuleVariant = {
  id: string;
  title: string;
  moduleSlug: string | null;
};

export type PrepChecklist = {
  items: unknown;
  completedAt: string | null;
};

export type PrepGuide = {
  checklist: PrepChecklist | null;
  moduleSlug: string;
  title: string;
  instructions: string;
  setup: string;
  rephrase: string;
  whenStuck: string;
  prepMinutes: number;
  estimatedMinutes: number;
  objectives: Array<string>;
  vocabulary: Array<PrepTerm>;
  prerequisites: Array<string>;
  misconceptions: Array<string>;
  materials: Array<string>;
  discussionBefore: Array<string>;
  turnAndTalk: Array<string>;
  discussionAfter: Array<string>;
  pacingGuide: Array<PrepPace>;
  guideLanguage: string;
  readerSupport: string;
};

export type PrepModule = {
  moduleSlug: string;
  hasPrep: boolean;
  checklist: PrepChecklist | null;
};

export type PrepPace = {
  label: string;
  minutes: number;
};

export type PrepTerm = {
  term: string;
  definition: string;
};

export type PreviewCohort = {
  id: string;
  name: string;
  band: string;
  sitePartner: string | null;
  facilitatorName: string | null;
};

export type PreviewEnrollment = {
  state: string;
  acceptedAt: string | null;
  source: string | null;
};

export type PreviewTrack = {
  slug: string;
  consentedSince: string | null;
  requested: boolean;
};

export type ProfileEdited = {
  success: boolean;
  user: EditedProfile;
};

export type Progress = {
  id: string;
  studentId: string;
  moduleSlug: string;
  lessonId: string | null;
  activityId: string;
  status: ProgressStatus;
  timeSpentS: number;
  updatedAt: string;
};

export type ProgressDistribution = {
  notStarted: number;
  inProgress: number;
  completed: number;
};

export type ProgressRow = {
  id: string;
  moduleSlug: string;
  activityId: string;
  status: ProgressStatus;
  updatedAt: string;
};

export type ProgressStatus = "IN_PROGRESS" | "COMPLETED";

export type ProgressUser = {
  id: string;
  name: string;
  email: string | null;
  role: string;
  school: string | null;
  subject: string | null;
  bio: string;
  grade: number | null;
  xp: number;
  level: string;
  streak: number;
  avatarUrl: string | null;
  createdAt: string;
  updatedAt: string;
  homeAccessEnabled: boolean;
  accountMode: AccountMode;
};

export type ProgressWithUser = {
  user: ProgressUser | null;
  progress: Array<ProgressRow>;
};

export type PulseResponse = {
  id: string;
  respondentId: string;
  courseId: string;
  kind: string;
  score: number;
  answers: unknown | null;
  createdAt: string;
};

export type PulseSummary = {
  preCount: number;
  postCount: number;
  avgPre: number | null;
  avgPost: number | null;
  delta: number | null;
};

export type Readiness = {
  status: string;
};

export type RecentMilestone = {
  user: UserName;
  historyWithheld: boolean;
  id: string;
  userId: string;
  trackSlug: string;
  moduleSlug: string;
  status: string;
  score: number | null;
  completedAt: string | null;
  artifacts: unknown | null;
  createdAt: string | null;
  updatedAt: string;
  hookCompleted: boolean;
  readingCompleted: boolean;
  lessonCompleted: boolean;
  practiceCompleted: boolean;
  homeworkSubmitted: boolean;
  homeworkResponse: string | null;
  quizCompleted: boolean;
  quizScore: number | null;
  timeSpentMinutes: number | null;
};

export type ReedlightJournal = {
  gradeBand: string;
  completedConditions: Array<string>;
};

export type RenamedCourse = {
  id: string;
  name: string;
  joinCode: string;
  enrollmentCount: number;
  createdAt: string;
};

export type ReportCohort = {
  id: string;
  name: string;
  sitePartner: string | null;
  startDate: string | null;
  endDate: string | null;
  status: string;
};

export type Reward = {
  xpDelta: number;
  levelDelta: number;
  energyDelta: number;
  hpDelta: number;
  newAbilitiesDelta: number;
};

export type SavedCheckpoint = {
  ok: boolean;
  id: string;
  timeSpentS: number;
  status: ProgressStatus;
};

export type SavedPrepChecklist = {
  id: string;
  teacherId: string;
  moduleSlug: string;
  items: unknown;
  completedAt: string | null;
  createdAt: string;
  updatedAt: string;
};

export type ServiceStatus = {
  status: string;
  service: string;
};

export type SetProgress = {
  current: number;
  target: number;
  complete: boolean;
};

export type SignedIn = {
  message: string;
  user: Account;
  token: string;
};

export type SignedInToClass = {
  message: string;
  user: ClassLoginStudent;
  token: string;
};

export type SignedInToCohort = {
  user: Account;
  token: string;
  cohort: JoinedCohort;
};

export type SpecialtyProgress = {
  set1: SetProgress;
  set2: SetProgress;
  set3: SetProgress;
};

export type SpecialtyStatus = {
  unlocked: boolean;
  completed: number;
  required: number;
  biotrailCompleted: boolean;
  sparbotsCompleted: boolean;
  qubitCoveCompleted: boolean;
  specialty: Archetype | null;
};

export type StreakActivity = {
  streak: number;
  longestStreak: number;
  freezeUsed: boolean;
  milestoneBadges: Array<BadgeAward>;
};

export type StreakBuckets = {
  zero: number;
  oneToThree: number;
  fourToSeven: number;
  eightToFourteen: number;
  fifteenPlus: number;
};

export type StreakWithoutDatabase = {
  streak: number;
  longestStreak: number;
  freezeUsed: boolean;
  degraded: boolean;
};

export type StudentAssignment = {
  id: string;
  title: string;
  description: string | null;
  activityId: string | null;
  activityTitle: string;
  moduleSlug: string | null;
  lessonId: string | null;
  dueDate: string;
  courseName: string;
  completed: boolean;
};

export type StudentBenchmark = {
  id: string;
  kind: BenchmarkKind;
  template: BenchmarkTemplate;
  completed: boolean;
  attempt: OwnBenchmarkAttempt | null;
  locked: boolean;
};

export type StudentCourse = {
  courseId: string;
  courseName: string;
  gradeBand: string;
  kind: string;
  enrolledAt: string;
};

export type StudentStats = {
  heartPower: number;
  brainJuice: number;
  lightningFast: number;
  superFocus: number;
  starPower: number;
  powerLevel: number;
  stage: string;
  specialtyProgress: SpecialtyProgress;
  xp: number;
  level: number;
};

export type Success = {
  success: boolean;
};

export type TeacherCourse = {
  id: string;
  name: string;
  joinCode: string;
  kind: string;
  enrollmentCount: number;
  createdAt: string;
};

export type TeacherResource = {
  id: string;
  title: string;
  description: string;
  type: string;
  moduleSlug: string | null;
  category: string;
  contentHtml: string | null;
  contentUrl: string | null;
  printable: boolean;
  titleEs: string | null;
  descriptionEs: string | null;
  contentHtmlEs: string | null;
  createdAt: string;
  updatedAt: string;
};

export type TermViewed =
  | {
      alreadyViewed: boolean;
    }
  | {
      alreadyViewed: boolean;
      totalViewed: number;
      badgeAwarded: BadgeAward | null;
    }
  | {
      alreadyViewed: boolean;
      degraded: boolean;
    };

export type TopBadge = {
  slug: string;
  name: string;
  count: number;
};

export type TrackUsage = {
  cohorts: Array<CohortRef>;
  learnerCount: number;
  completionCount: number;
};

export type Unit = {
  id: string;
  moduleId?: string;
  title: string;
  order: number;
  teacherId?: string;
  lessons: Array<Lesson>;
};

export type UnitWithProgress = {
  id: string;
  moduleId?: string;
  title: string;
  order: number;
  teacherId?: string;
  lessons: Array<LessonWithProgress>;
};

export type UnlockedAbility = {
  id: string;
  avatarId: string;
  abilityId: string;
  equipped: boolean;
  Ability: Ability;
};

export type UpdatedIcons = {
  message: string;
  count: number;
};

export type UserName = {
  name: string;
};

export type UserProfile = {
  id: string;
  name: string;
  email: string | null;
  role: string;
  school: string | null;
  subject: string | null;
  avatar: string | null;
  created_at: string;
};

export type VisibleMilestone = {
  historyWithheld: boolean;
  id: string;
  userId: string;
  trackSlug: string;
  moduleSlug: string;
  status: string;
  score: number | null;
  completedAt: string | null;
  artifacts: unknown | null;
  createdAt: string | null;
  updatedAt: string;
  hookCompleted: boolean;
  readingCompleted: boolean;
  lessonCompleted: boolean;
  practiceCompleted: boolean;
  homeworkSubmitted: boolean;
  homeworkResponse: string | null;
  quizCompleted: boolean;
  quizScore: number | null;
  timeSpentMinutes: number | null;
};

export type WeeklyEvidence = {
  windowStart: string;
  windowEnd: string;
  rosterSize: number;
  activeStudents: number;
  gameCompletions: number;
  studentsWithGameFinish: number;
};

export type WeeklyReport = {
  windowDays: number;
  modulesCompleted: number;
  newEnrollments: number;
  inactiveLearners: Array<InactiveLearner>;
  capstonesInProgress: number;
  recentActivity: Array<RecentMilestone>;
};

export type WithRewards<T> = {
  gamification: WorkRewards;
} & T;

export type WorkRewards = {
  award: XpAward | null;
  badges: Array<BadgeAward>;
  moduleCompleted: boolean;
};

export type XpAward = {
  amount: number;
  newTotal: number;
  newLevel: number;
  leveledUp: boolean;
  tier: LevelTier;
  /** Node has never filled it. */
  newBadges: [];
};

export type XpEvent = {
  id: string;
  userId: string;
  amount: number;
  source: string;
  sourceRefId: string | null;
  metadata: unknown | null;
  createdAt: string;
};

export type XpLeader = {
  userId: string;
  name: string;
  email: string | null;
  xp: number;
};

export type XpProgress = {
  current: number;
  needed: number;
};
