// Writes js.json, jsonb.json, query.json, strict.json and zod.json: what Node 20 and Zod 3.25 answer.
// Run: BB_NODE=<node 20> $BB_NODE crates/server/tests/golden/gen.mjs <node_modules with zod>
import { createRequire } from "node:module";
import { writeFileSync } from "node:fs";
import { resolve, dirname } from "node:path";
import { fileURLToPath } from "node:url";

if (!process.version.startsWith("v20."))
  throw new Error("Node 20 writes these files");
const { z } = createRequire(resolve(process.argv[2], "x.js"))("zod");
const out = dirname(fileURLToPath(import.meta.url));

let seed = 7;
const rnd = (n) => {
  seed = (Math.imul(seed, 1103515245) + 12345) >>> 0;
  return Math.floor((seed / 4294967296) * n);
};
const pick = (a) => a[rnd(a.length)];

// --- JSON.parse and JSON.stringify -----------------------------------------
const texts = [
  "",
  " ",
  "\n",
  "{",
  "[",
  "{}",
  "[]",
  '{"a":1}',
  '{"a":1',
  '{"a"',
  '{"a":',
  "{a:1}",
  "{'a':1}",
  '{"a":1,}',
  "[1,]",
  "[1",
  "[1 2]",
  '{"a" 1}',
  '{"a":1 "b":2}',
  '{"b":1,"a":2,"b":3}',
  '{"2":1,"1":2,"x":0,"01":4,"4294967294":5,"4294967295":6,"-1":7}',
  '{"__proto__":1}',
  '{"__proto__":{"a":1},"b":2}',
  "nul",
  "null",
  "nullx",
  "tru",
  "true",
  "false",
  "falsy",
  "undefined",
  "NaN",
  "Infinity",
  "-",
  "-0",
  "-1",
  "+1",
  "01",
  "1.",
  ".5",
  "1.5",
  "1e",
  "1e5",
  "1e400",
  "-1e400",
  "1E+2",
  "1e-7",
  "123456789012345680000",
  "1e21",
  "1e20",
  "0.1",
  "0.000001",
  "0.0000001",
  "5e-324",
  "1.7976931348623157e308",
  "9007199254740993",
  '"abc',
  '"abc"',
  '"\\x"',
  '"\\u12"',
  '"\\u12G4"',
  '"\\u0041"',
  '"\\ud83d\\ude00"',
  '"\\n\\t\\b\\f\\r\\/\\\\\\""',
  '"a\nb"',
  '"a\tb"',
  '"\u0001"',
  '"é€😀"',
  '"\u2028\u2029\u007f"',
  "[1,2,3]x",
  "{} {}",
  "// c",
  "/* c */1",
  '{"a":[1,{"b":null}]}',
  '{"a":[1,{"b":nul}]}',
  "[[[[[]]]]]",
  "[[[[[]]]]",
  "\ufeff{}",
  "\u00a0{}",
  '{"a":"' + "x".repeat(60) + '",}',
  "[" + "1,".repeat(60) + "x" + ",1".repeat(60) + "]",
  "x".repeat(60),
  "[" + '"é",'.repeat(20) + "x]",
  '{"😀":x}',
  '{"a":1}}',
  "]",
  "}",
  ",",
  ":",
  '"',
  "\\",
  "<html>",
  "a=1&b=2",
  '{"moduleSlug":"stem-1",\n "x": oops}',
];
const good = JSON.stringify({
  id: "a1",
  list: [1, 2.5, null, true],
  nested: { "k é": "v\n", z: [] },
  n: -12e3,
  s: "😀",
});
const junk = [
  "x",
  '"',
  "{",
  "}",
  "[",
  "]",
  ",",
  ":",
  "\\",
  "0",
  "-",
  ".",
  "e",
  " ",
  "\n",
  "é",
  "😀",
  "\u0000",
  "t",
  "n",
];
for (let i = 0; i < 700; i++) {
  const chars = [...good];
  const at = rnd(chars.length);
  const how = rnd(4);
  if (how === 0) chars.splice(at, 1);
  else if (how === 1) chars.splice(at, 0, pick(junk));
  else if (how === 2) chars[at] = pick(junk);
  else chars.length = at;
  texts.push(chars.join(""));
}
const js = texts.map((text) => {
  try {
    return [text, 1, JSON.stringify(JSON.parse(text))];
  } catch (e) {
    return [text, 0, e.message];
  }
});
writeFileSync(resolve(out, "js.json"), JSON.stringify(js) + "\n");

// --- What Postgres prints of a jsonb, read and printed again ------------------
const digits = (n) => "9".repeat(n);
const numbers = [
  "0",
  "-1",
  "1.50",
  "-1.50",
  "0.0",
  "0.1",
  "0.30000000000000004",
  "0.000001",
  "0.0000001",
  "-0.00000012345",
  "1" + "0".repeat(20),
  "1" + "0".repeat(21), // 1e21
  "-1" + "0".repeat(21),
  "1" + "0".repeat(400), // Infinity
  "123456789012345678901",
  "-9007199254740993",
  "1234567890.123456789",
];
for (const n of [14, 15, 16, 17, 18])
  numbers.push(digits(n), "-" + digits(n), "1" + "2".repeat(n - 1));
const strings = [
  '""',
  '"a"',
  '"1"',
  '"\\u0001\\u001f\\b\\f\\n\\r\\t\\"\\\\/\u007f"',
  '"\u00e9 \u6f22 \ud83d\ude00 \u2028"',
  '"a, b: {c}"',
  '"\\\\"',
  '"\\": 1, \\""',
];
const keys = [
  '"a"',
  '"b c"',
  '"1a"',
  '"01"',
  '"1"',
  '"10"',
  '"4294967295"',
  '"-1"',
  '"\\"1"',
  '""',
  '"\\n"',
];
const stored = [
  ...numbers,
  ...strings,
  "null",
  "true",
  "false",
  "[]",
  "{}",
  "[[], {}, [[]], [{}]]",
  '{"": [], "a": {"b": {"c": {}}}}',
  ...keys.map((key) => `{"_": 1, ${key}: {}}`),
];
const value = (depth) => {
  const kind = rnd(depth > 0 ? 6 : 3);
  if (kind === 0) return pick(numbers);
  if (kind === 1) return pick(strings);
  if (kind === 2) return pick(["null", "true", "false", "[]", "{}"]);
  const some = Array.from({ length: rnd(4) }, () => value(depth - 1));
  if (kind === 3) return `[${some.join(", ")}]`;
  const names = keys.slice(rnd(keys.length));
  const pairs = some.slice(0, names.length).map((v, i) => `${names[i]}: ${v}`);
  return `{${pairs.join(", ")}}`;
};
while (stored.length < 700) stored.push(value(4));
writeFileSync(
  resolve(out, "jsonb.json"),
  JSON.stringify(stored.map((t) => [t, JSON.stringify(JSON.parse(t))])) + "\n",
);

// --- Query strings, as Express's extended parser and the HPP guard leave them --
const queries = [
  "",
  "a",
  "a=",
  "a=1",
  "a=1&b=2",
  "=1",
  "&&a=1&",
  "a=1=2",
  "a==",
  "a=b+c",
  "a=b%20c",
  "a=%zz",
  "a=%C3%A9",
  "a=%E9",
  "%61=1",
  "a%3Db=1",
  "a+b=1",
  "é=ü",
  "a=1&a=2",
  "a=1&a=2&a=",
  "a=&a=",
  "a[]=1",
  "a[]=1&a[]=2",
  "a[]",
  "a[]=",
  "a=1&a[]=2",
  "a[]=1&a=2",
  "a[0]=x",
  "a[1]=x",
  "a[1]=x&a[0]=y",
  "a[20]=x",
  "a[21]=x",
  "a[01]=x",
  "a[-1]=x",
  "a[b]=1",
  "a[b]=1&a[c]=2",
  "a[b]=1&a[b]=2",
  "a[b][c]=1",
  "a[b][]=1",
  "a[][b]=1&a[][c]=2",
  "a[0][b]=1&a[0][c]=2",
  "a[0][b]=1&a[1][b]=2",
  "a[b][c][d][e][f][g][h]=1",
  "a[b]=1&a=2",
  "a=2&a[b]=1",
  "a[0]=1&a[b]=2",
  "a[b=1",
  "a]b=1",
  "[a]=1",
  "[]=1",
  "[0]=1",
  "a%5Bb%5D=1",
  "a%5b%5d=1&a%5b%5d=2",
  "__proto__=1",
  "a[__proto__]=1",
  "toString=1",
  "a[toString]=1",
  "2=b&1=a",
  "a[]=x&a[b]=y",
  "a[b]=y&a[]=x",
  "a.b=1",
  "a=1,2",
  "a[]=1&a[]=2&b=3&b=4",
  Array.from({ length: 21 }, (_, i) => `a=${i}`).join("&"),
  Array.from({ length: 23 }, (_, i) => `a[]=${i}`).join("&"),
  Array.from({ length: 1002 }, (_, i) => `k${i % 3}=${i}`)
    .join("&")
    .replaceAll("k", "k"),
];
const qs = createRequire(resolve(process.argv[2], "x.js"))("qs");
writeFileSync(
  resolve(out, "query.json"),
  JSON.stringify(
    queries.map((q) => {
      const query = qs.parse(q, { allowPrototypes: true });
      for (const key in query)
        if (Array.isArray(query[key]))
          query[key] = query[key][query[key].length - 1];
      return [q, JSON.stringify(query)];
    }),
  ) + "\n",
);

// --- What express.json refuses before it parses ---------------------------------
const strict = [
  "x",
  "  x",
  "hello world",
  "1",
  '"a string body that is long enough"',
  "   null",
  "\n\ttrue and more text after it",
  " ",
  "\n",
  "undefined",
  "NaN",
  "é",
  "😀",
  "          x          y",
  "{",
  "  [",
  "\u00a0{}",
];
writeFileSync(
  resolve(out, "strict.json"),
  JSON.stringify(
    strict.map((body) => {
      const first = /^[\x20\x09\x0a\x0d]*([^\x20\x09\x0a\x0d])/.exec(body)?.[1];
      if (first === "{" || first === "[") return [body, null];
      const index = body.indexOf(first);
      const partial =
        index === -1
          ? ""
          : body.substring(0, index) + "#".repeat(body.length - index);
      try {
        JSON.parse(partial);
      } catch (e) {
        return [
          body,
          e.message.replace(/#+/g, (m) =>
            body.substring(index, index + m.length),
          ),
        ];
      }
    }),
  ) + "\n",
);

// --- Zod ---------------------------------------------------------------------
const slug = z
  .string()
  .min(1, "Slug is required")
  .max(8, "Slug too long")
  .regex(/^[a-z0-9-]+$/, "Invalid slug");
const reading = z.number().int().min(0).max(6);
export const schemas = {
  string: z.string(),
  lengths: z.string().min(2).max(4),
  exact: z.string().length(3),
  exactMsg: z.string().length(3, "three"),
  trimmed: z.string().trim().min(1, "Required text").max(5),
  lower: z
    .string()
    .email("Invalid email")
    .max(20, "Email too long")
    .toLowerCase(),
  email: z.string().email(),
  uuid: z.string().uuid(),
  datetime: z.string().datetime(),
  plainRegex: z.string().regex(/^[a-z]+$/),
  slug,
  number: z.number(),
  count: z.number().int().nonnegative().max(100, "too many"),
  positive: z.number().int().positive().max(Number.MAX_SAFE_INTEGER),
  range: reading,
  half: z.number().min(0.5).max(1.5),
  boolean: z.boolean(),
  unknown: z.unknown(),
  literal: z.literal("yes"),
  literalNumber: z.literal(3),
  literalTrue: z.literal(true),
  enum: z.enum(["AI", "QUANTUM", "BIOTECH"]),
  one: z.enum(["only"]),
  nullable: z.enum(["fixed", "module"]).nullable(),
  nullish: z.string().max(4).optional().nullable(),
  defaulted: z.number().int().optional().default(0),
  caught: z.string().max(3).catch("x"),
  array: z.array(z.string().max(3)).min(1).max(3),
  arrayMsg: z.array(z.number()).min(2, "two please").max(3, "three at most"),
  arrayLength: z.array(z.boolean()).length(2),
  tuple: z.tuple([reading, reading]),
  record: z.record(z.string(), z.number().max(5)),
  union: z.string().email().max(20).optional().or(z.literal("")),
  unionTypes: z.union([
    z.number().int(),
    z.string().max(3),
    z.object({ a: z.number() }),
  ]),
  object: z.object({
    slug,
    id: z.string().max(5).optional(),
    n: z.number().int().optional().default(0),
    done: z.boolean().optional(),
  }),
  strict: z.object({ a: z.number(), b: z.string().optional() }).strict(),
  loose: z.object({ a: z.number(), b: z.string().optional() }).passthrough(),
  partial: z.object({ a: z.number(), b: z.string() }).partial(),
  nested: z.object({
    list: z
      .array(
        z
          .object({ a: z.tuple([reading, reading]), kind: z.enum(["p", "q"]) })
          .strict(),
      )
      .max(2),
    extra: z.record(z.string(), z.unknown()).optional(),
  }),
  refined: z
    .object({ a: z.number(), b: z.number() })
    .refine((v) => v.a < v.b, "a before b"),
  refinedPlain: z.string().refine((v) => v !== "bad"),
  refinedPath: z
    .object({ a: z.number().max(5), b: z.number() })
    .refine((v) => v.a < v.b, { message: "a before b", path: ["b"] }),
  superRefined: z.object({
    inner: z
      .object({ a: z.number(), b: z.unknown().optional() })
      .superRefine((v, ctx) => {
        if (v.a > 3)
          ctx.addIssue({ code: "custom", path: ["a"], message: `a is ${v.a}` });
        if (v.b !== undefined)
          ctx.addIssue({ code: "custom", path: ["b"], message: "no b" });
      }),
  }),
};
const values = [
  undefined,
  null,
  true,
  false,
  0,
  1,
  3,
  6,
  7,
  -1,
  2.5,
  1.5,
  0.4,
  101,
  1e21,
  9007199254740992,
  "",
  "a",
  "yes",
  "bad",
  "abc",
  "abcd",
  "abcde",
  "  ab  ",
  "   ",
  "\u00a0\ufeffab\u2003",
  "😀😀",
  "AI",
  "ai",
  "only",
  "fixed",
  "é",
  "slug-1",
  "Slug 1",
  "slug-too-long",
  "a@b.co",
  "A@B.CO",
  "a@b",
  "a.b@c-d.com",
  ".a@b.co",
  "a..b@c.co",
  "a.@b.co",
  "a@-b.co",
  "a@b-.co",
  "a@b.c",
  "a@b.c1",
  "a'b@c.co",
  "a b@c.co",
  "a@b@c.co",
  "é@b.co",
  "a@b.co\n",
  "someone@averylongdomain.example",
  "123e4567-e89b-12d3-a456-426614174000",
  "123E4567-E89B-12D3-A456-426614174000",
  "123e4567e89b12d3a456426614174000",
  "123e4567-e89b-12d3-a456-42661417400g",
  "2024-01-01T00:00:00Z",
  "2024-01-01T00:00Z",
  "2024-02-29T23:59:59.123456Z",
  "2023-02-29T00:00:00Z",
  "1900-02-29T00:00:00Z",
  "2000-02-29T00:00:00Z",
  "2024-13-01T00:00:00Z",
  "2024-04-31T00:00:00Z",
  "2024-01-01T24:00:00Z",
  "2024-01-01T00:60:00Z",
  "2024-01-01T00:00:60Z",
  "2024-01-01T00:00:00.Z",
  "2024-01-01T00:00:00+00:00",
  "2024-01-01",
  "2024-01-01t00:00:00z",
  [],
  [1],
  [1, 2],
  [1, 2, 3],
  [1, 2, 3, 4],
  [7, 1],
  [1, 2.5, 9],
  ["a", "b"],
  ["abcd", 1, "x", "y"],
  [true, false],
  [true],
  [null],
  {},
  { a: 1 },
  { a: "1" },
  { a: 1, b: 2 },
  { a: 2, b: 1 },
  { a: 9, b: 1 },
  { a: 1, b: "x" },
  { a: 1, b: null },
  { a: 1, c: 3, "d'e": 4 },
  { x: 6, y: 2, z: "q" },
  { slug: "ok" },
  { slug: "ok", id: "123456", n: 1.5, done: "no", extra: 1 },
  { slug: "NOT ok at all" },
  { slug: null, id: null },
  { inner: { a: 1 } },
  { inner: { a: 4, b: 0 } },
  { inner: { a: "4", b: 0 } },
  { inner: null },
  { list: [] },
  { list: [{ a: [1, 2], kind: "p" }] },
  {
    list: [
      { a: [1, 9], kind: "z", q: 1 },
      { a: [1] },
      { a: [1, 2, 3], kind: "q" },
    ],
    extra: { k: 1 },
  },
  { list: "x", extra: 3 },
];
const zod = [];
for (const [name, schema] of Object.entries(schemas)) {
  for (const value of values) {
    const r = schema.safeParse(value);
    zod.push([
      name,
      value === undefined ? 0 : 1,
      value ?? null,
      r.success ? 1 : 0,
      r.success
        ? (JSON.stringify(r.data) ?? "null")
        : JSON.stringify([r.error.issues, r.error.flatten()]),
    ]);
  }
}
writeFileSync(resolve(out, "zod.json"), JSON.stringify(zod) + "\n");
