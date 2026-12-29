export function Comp() { return null; }
export function Parent() { return null; }
export function go() {}
export const App = () => <Parent a={go()}><div onClick={() => go()} /><Comp /><ns.Comp /></Parent>;
function Plain() { return <Comp />; }
function Member() { return <ns.Parent>x</ns.Parent>; }
const top = <Comp />;
class View { render() { return <Parent>{this.part()}</Parent>; } part() { return null; } }
class Owns { render() { return <this.Widget a={<this.Pane>x</this.Pane>}><this.ns.Widget /></this.Widget>; } }
function Tags() { return <My-card><_Foo /><$Bar>x</$Bar><My-row /><Él /></My-card>; }
const genConst = function* () { go(); };
const genAs = (function* () { go(); }) as Handler;
const views = {
  show: () => <Comp />,
  load: async () => go(),
  draw: function () { return <Parent />; },
  reset() {},
  visible: true,
  [key]: () => null,
  1: () => null,
};
