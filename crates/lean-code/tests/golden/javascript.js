class K {
  m() {}
  static s() {}
  #p() {}
  f = () => 1;
  plain = 1;
  constructor() {}
  get q() { return 1; }
}
function f1() {}
function* g1() {}
async function a1() {}
const c1 = () => {};
let l1 = function () {};
var v1 = () => {};
const parenthesised = (() => 1);
const K1 = 1;
const k2 = 2;
let LET3 = 3;
var VAR4 = 4;
export const CT = 5;
module.exports.foo = function () {};
exports.bar = () => {};
module.exports = { baz() {}, qux: () => {}, plain: 1 };
w = function () {};

function j01() {}
function j02() {}
class J03 {}
function j04() {}
function j05() {}
function j06() {}
function J07() {}

function uPlain() { j01(); }
function uMethod() { a.j02(); }
function uNew() { new J03(); }
module.exports = { uPair: () => j04(), uShort() { j05(); } };
x.uAssigned = function () { j06(); };
const uJsx = () => <J07 />;
j01();

// Assigned functions: only exports and prototypes name one.
exports.viaExports = () => one();
module.exports.viaModule = function () { two(); };
Thing.prototype.viaPrototype = function () { one(); };
other.viaOther = function () { two(); };
module.exports = function ownName() { one(); };
Thing.prototype.hiddenName = function shownName() { two(); };
const boundName = function innerName() {};
register(class PassedClass {});

// Whitespace does not change what is exported.
module
  .exports
  .wrapped = () => one();
other.exports.notExported = () => two();
class Builds { #Made; make() { new this.Widget(); new ns.Widget(); new this.ns.Widget(); new this.#Made(); } }
function Tags() { return <My-card><_Foo /><$Bar>x</$Bar><My-row /></My-card>; }
function uBy(x) { j01.call(x, 1); j01?.apply(x, []); x.j02.call(x); j01.bind(x); }
const pairA = () => one(), pairB = () => two();
var pairC = () => one(),
  pairD = function () { two(); };
import defaultIn, { namedIn, otherIn as renamedIn } from './in';
import * as space from './in';
const { requiredIn, longIn: shortIn } = require('./in');
const wholeIn = require('./in');
const client = { call() {}, apply() {} };
function uThrough(param) { defaultIn.call(1); namedIn.apply(1); renamedIn.call(1); requiredIn.call(1); shortIn.apply(1); wholeIn.call(1); }
function uNoFunction(param) { Reflect.apply(param, null, []); client.call(); param.call(1); J03.call(1); space.call(1); otherIn.call(1); longIn.call(1); }
