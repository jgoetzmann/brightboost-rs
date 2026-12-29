// Everything the differential test compares, from the real TypeScript.
export * from "../../../shared/greatwork-engine/index";
export { key } from "../../../shared/greatwork-engine/board";
export {
  GOLDENS,
  at,
  bondedThree,
  collide,
  grown,
  simplified,
  traceBytes,
  transfer,
} from "../../../shared/greatwork-engine/__tests__/fixtures";
export * as advanced from "../../../shared/progression/advanced";
export * as lagoon from "../../../shared/progression/lagoon";
export * as reedlight from "../../../shared/progression/reedlight";
export * as stemSetIds from "../../../shared/progression/stemSetIds";
export * as workshop from "../../../shared/progression/workshop";
// What the Node server did with a machine: two of its files, as they were (crates/scans/tests/node_sources.rs).
export { saveMachine } from "./node/greatWorkMachines";
export { finishGreatWork } from "./node/greatWorkCompletion";
