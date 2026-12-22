use super::*;

fn eval_ts(source: &str) -> Value {
    let program = compile_with_libraries(source, libraries::builtin())
        .unwrap_or_else(|err| panic!("failed to compile TS source:\n{source}\nerror: {err:#}"));
    let mut rt = Runtime::new(program, ENTRY, Vec::new()).expect("runtime init");
    match rt.next() {
        State::Returned(val) => val,
        other => panic!("expected Returned, got {other:?}"),
    }
}

#[test]
fn ts_types_interfaces_generics_overloads_and_assertions_run_cleanly() {
    let result = eval_ts(
        r#"
        import type { Foo } from "io";
        declare const ambientUnused: number;
        interface Point {
            x: number;
            y: number;
            label?: string;
        }
        type Pair<T, U = T> = [T, U];

        function wrap(v: number): string;
        function wrap(v: string): string;
        function wrap(v: number | string): string {
            return String(v);
        }

        function identity<T>(this: unknown, value: T): T {
            return value;
        }

        const p = { x: 3, y: 4 } satisfies Point;
        const tuple: Pair<number> = [p.x as number, (<number>p.y)!];
        const readonlyArr = [10, 20] as const;
        const boxed = identity<number>(tuple[0] + tuple[1]);
        const obj: { count?: number } = {};
        (obj.count as number) = boxed + readonlyArr[1];
        return {
            wrapped: [wrap(7), wrap("ok")],
            total: obj.count!,
        };
        "#,
    );
    assert_eq!(result, json!({ "wrapped": ["7", "ok"], "total": 27 }));
}

#[test]
fn ts_parameter_properties_work_in_base_and_derived_classes() {
    let result = eval_ts(
        r#"
        interface Named {
            readonly name: string;
        }
        abstract class Entity implements Named {
            abstract describe(): string;
            constructor(public readonly name: string, protected level: number = 1) {}
        }
        class Hero extends Entity {
            override describe(): string {
                return `${this.name}:${this.level}:${this.role}:${this.power}`;
            }
            constructor(
                name: string,
                private readonly role: string,
                public power: number = 99,
            ) {
                super(name, 5);
            }
        }
        const h = new Hero("Ada", "mage");
        return [h.name, h.power, h.describe()];
        "#,
    );
    assert_eq!(result, json!(["Ada", 99, "Ada:5:mage:99"]));
}

#[test]
fn ts_numeric_string_and_const_enums_and_namespaces_work() {
    let result = eval_ts(
        r#"
        enum Status {
            Idle,
            Running = 10,
            Done,
            Failed = -1,
        }
        enum Dir {
            Up = "UP",
            Down = "DOWN",
        }
        const enum Flags {
            Read = 1,
            Write = 2,
        }
        namespace MathUtil {
            export const factor: number = 3;
            export function scale(v: number): number {
                return v * factor;
            }
        }
        return {
            vals: [Status.Idle, Status.Running, Status.Done, Status.Failed],
            rev: [Status[0], Status[10], Status[11], Status[-1]],
            dir: [Dir.Up, Dir.Down],
            flags: Flags.Read | Flags.Write,
            scaled: MathUtil.scale(7),
        };
        "#,
    );
    assert_eq!(
        result,
        json!({
            "vals": [0, 10, 11, -1],
            "rev": ["Idle", "Running", "Done", "Failed"],
            "dir": ["UP", "DOWN"],
            "flags": 3,
            "scaled": 21,
        })
    );
}

#[test]
fn esm_exports_and_default_export_work_and_populate_commonjs_exports() {
    let result = eval_ts(
        r#"
        export type UserId = string;
        export interface User { id: UserId; name: string; }
        export const version: number = 2;
        export function greet(u: User): string {
            return `hi ${u.name}`;
        }
        export enum Role { Admin = "admin" }
        const hidden = 42;
        export { hidden as answer };
        export default function mainExport(): string {
            return greet({ id: "1", name: "QA" });
        }
        return {
            version: exports.version,
            greeted: exports.default(),
            role: module.exports.Role.Admin,
            answer: exports.answer,
        };
        "#,
    );
    assert_eq!(
        result,
        json!({
            "version": 2,
            "greeted": "hi QA",
            "role": "admin",
            "answer": 42,
        })
    );
}

#[test]
fn ts_program_suspends_snapshots_and_resumes_across_host_effect() {
    let source = r#"
        import { type ReadResult, read } from "io";
        interface Summary { path: string; bytes: number; }
        class Report {
            constructor(public readonly path: string, public readonly content: string) {}
            toSummary(): Summary {
                return { path: this.path, bytes: this.content.length };
            }
        }
        const raw = read({ path: "demo.ts" }) as string;
        const rep = new Report("demo.ts", raw);
        return rep.toSummary();
    "#;
    let program = compile_with_libraries(source, libraries::builtin()).expect("compile TS");
    let mut rt = Runtime::new(program, ENTRY, Vec::new()).expect("new runtime");
    let action = match rt.next() {
        State::Action(a) => a,
        other => panic!("expected Action, got {other:?}"),
    };
    match &action.kind {
        ActionKind::Tool { name, .. } => assert_eq!(name, "read_file"),
        other => panic!("expected Tool(read_file), got {other:?}"),
    }
    let snap = serde_json::to_string(&rt).expect("serialize suspended TS VM");
    let mut restored: Runtime = serde_json::from_str(&snap).expect("restore suspended TS VM");
    restored.resume(json!("hello ts"), false).expect("resume");
    let finished = match restored.next() {
        State::Returned(v) => v,
        other => panic!("expected Returned, got {other:?}"),
    };
    assert_eq!(finished, json!({ "path": "demo.ts", "bytes": 8 }));
}

#[test]
fn ts_uncalled_functions_respects_overloads_ambient_and_exports() {
    uncalled_functions(
        r#"
        declare function hostOnly(x: number): void;
        export function exportedHelper(x: number): number { return x + 1; }
        function overloaded(x: number): number;
        function overloaded(x: string): string;
        function overloaded(x: number | string): number | string { return x; }
        return overloaded(1);
        "#,
        None,
    )
    .expect("exported, ambient, and called overloaded functions must pass");
}

#[test]
fn ts_works_in_repl_segments_with_exports() {
    let mut rt = Runtime::new_repl(libraries::builtin()).expect("new repl runtime");
    let state = rt
        .append_segment(
            r#"
            export interface Item { n: number }
            export const item: Item = { n: 21 };
            export function double(x: Item): number { return x.n * 2; }
            return double(item);
            "#,
            libraries::builtin(),
            true,
        )
        .expect("append TS segment");
    match state {
        State::Returned(val) => assert_eq!(val, json!(42)),
        other => panic!("expected Returned(42), got {other:?}"),
    }
}
