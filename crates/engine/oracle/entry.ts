// Everything the differential test compares, from the real TypeScript.
export * from "../../../src/shared/greatwork-engine/index";
export { key } from "../../../src/shared/greatwork-engine/board";
export {
  GOLDENS,
  at,
  bondedThree,
  collide,
  grown,
  simplified,
  traceBytes,
  transfer,
} from "../../../src/shared/greatwork-engine/__tests__/fixtures";
export * as advanced from "../../../src/shared/progression/advanced";
export * as lagoon from "../../../src/shared/progression/lagoon";
export * as reedlight from "../../../src/shared/progression/reedlight";
export * as stemSetIds from "../../../src/shared/progression/stemSetIds";
export * as workshop from "../../../src/shared/progression/workshop";
// What the Node server did with a machine: two of its files, as they were (crates/scans/tests/node_sources.rs).
export { saveMachine } from "./node/greatWorkMachines";
export { finishGreatWork } from "./node/greatWorkCompletion";
