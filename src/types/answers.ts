import type { Answers } from "./api";

export type * from "./api";

type Method = "GET" | "POST" | "PUT" | "PATCH" | "DELETE";

type Segments<Path extends string> = Path extends `${infer Head}/${infer Rest}`
  ? [Head, ...Segments<Rest>]
  : [Path];

/** Whether a path is one of a route: `:id` stands for any one segment. */
type Fits<Route extends string[], Path extends string[]> = Route extends [
  infer Wanted extends string,
  ...infer MoreWanted extends string[],
]
  ? Path extends [
      infer Given extends string,
      ...infer MoreGiven extends string[],
    ]
    ? Wanted extends `:${string}`
      ? Fits<MoreWanted, MoreGiven>
      : Given extends Wanted
        ? Fits<MoreWanted, MoreGiven>
        : false
    : false
  : Path extends []
    ? true
    : false;

type WithoutQuery<Path extends string> =
  Path extends `${infer Before}?${string}` ? Before : Path;

type Matching<M extends Method, Path extends string> = {
  [Route in keyof Answers]: Route extends `${M} /api${infer Pattern}`
    ? Fits<Segments<Pattern>, Segments<WithoutQuery<Path>>> extends true
      ? Route
      : never
    : never;
}[keyof Answers];

/**
 * What the server answers to a path below `/api`, such as `/teacher/courses/${id}`. `unknown` for a path that is only
 * a `string`, and for one that no route has: its answer cannot be read without a cast that shows it.
 */
export type AnswerTo<M extends Method, Path extends string> = [
  Matching<M, Path>,
] extends [never]
  ? unknown
  : Answers[Matching<M, Path>];

/**
 * An answer some of whose keys the client knows more about than the server says, such as the words that a text can be.
 * A key that the answer does not have, and a type that it cannot be, are errors.
 */
export type Narrowed<
  Answer,
  More extends {
    [Key in keyof More]: Key extends keyof Answer ? Answer[Key] : never;
  },
> = Omit<Answer, keyof More> & More;
