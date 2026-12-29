enum E { A, B }
declare enum DE { X }
namespace Ns { export function inNs() {} export const IN_NS = 1; }
declare module "ext" { function extFn(): void; }
abstract class Abs {
  abstract foo(): void;
  bar = () => 1;
  #priv() {}
  static st = 3;
  get g() { return 1; }
  constructor() { super(); }
  ["computed"]() {}
  "quoted"() {}
}
interface I { p: string; meth(): void; fnprop: () => void; new (): I; }
type Obj = { tm(): void };
type Fn = () => void;
const lower = 1;
const Upper = 2;
const UPPER = 3;
const A = 1;
export const EXPORTED = 1;
let LETC = 4;
var VARC = 5;
let letFn = () => 1;
var varFn = function () {};
const namedFn = function inner() {};
const gen = function* () {};
const parenthesised = (() => 1);
const typed = ((x: number) => x) as Fn;
const CONST_FN = () => 1;
const wrapped = memo(() => 1);
const WRAPPED = memo(function Inside() {});
const obj = { m() {}, arrow: () => 1, asyncArrow: async () => t01(), fnp: function () {}, "q-k": () => 1, NESTED: 1 };
x.y = () => 1;
const { dA, DB } = obj;
export default function () {}
function outer() {
  const INNER = 1;
  function nested() {}
  const arrow = () => {};
  class Local {}
  type LT = 1;
}
function over(a: string): void;
function over(a: number): void;
function over(a: any) {}
declare function declared(): void;
declare const DC: number;
function* generator() {}

function t01() {}
function t02() {}
function t03() {}
function t04() {}
function t05() {}
function t06() {}
class T07 {}
class T08 {}
function t09() {}
function t10() {}
function t11() {}
function t12() {}
function t13() {}
function t14() {}
function t15() {}
function t16() {}
function t17() {}
function t18() {}

function uPlain() { t01(); }
function uMethod() { a.t02(); }
function uOptional() { a?.t03(); }
function uChain() { a.b.c.t04(); }
function uTagged() { t05`x`; }
function uValue() { run(t06); }
function uNew() { new T07(); }
function uNewMember() { new ns.T08(); }
function uParenthesised() { (t09)(); }
function uNonNull() { t10!(); }
function uTyped() { t11<string>(); }
function uIndex() { a["t12"](); }
const uArrow = () => t13();
const uNested = () => { const inNested = () => t14(); inNested(); };
test("x", () => { t15(); });
class U { uThis() { this.t16(); super.t16(); } uField = () => t17(); other = t18(); }
const U_MEMO = memo(() => { t18(); });

// Constants in namespaces, and functions behind a cast.
namespace Scoped {
  export const SCOPED_OUT = 1;
  const SCOPED_IN = 2;
}
if (one) {
  const IN_BRANCH = 1;
}
const castAs = (() => one()) as Handler;
const castSatisfies = (function () { two(); }) satisfies Handler;
const castTwice = (() => 1) as unknown as Handler;
const castNone = (() => 1);

class Builds { #Made: any; make() { new this.Widget(); new ns.Widget(); new this.ns.Widget(); new this.#Made(); } }
function uBy(x) { j01.call(x, 1); j01?.apply(x, []); x.j02.call(x); j01.bind(x); }
async function uAwait(x) { await j01<T>(1); await x.j02<T>(1); await this.j02<T>(1); !j01<T>(1); !await j01<T>(1); !await this.j02<T>(1); }
const pairA = () => one(), pairB = () => two();
const pairC = (() => one()) as Handler, pairD = (() => two()) as Handler;
const genAsync = async function* () { one(); }, GEN_CAPS = function* () { two(); };
const genAs = (function* () { one(); }) as Handler, genSatisfies = (function* () { two(); }) satisfies Handler;
var genVar = function* () { one(); };
class GenField { genField = function* () { two(); }; }
