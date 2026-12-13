package main

type S struct{ F int }
type I interface {
	M()
	N() int
}
type Alias = S
type B int
type G[T any] struct{ v T }
type FT func()
type MP map[string]int
type (
	P1 struct{}
	P2 int
)

var V1 = 1
var v2, v3 int
var (
	V4 = 1
	v5 = g01()
)

const C1 = 1
const (
	C2 = iota
	c3
	C4, C5 = 1, 2
)

func main() {
	x := 1
	const L = 2
	var lv = 3
	type LT struct{}
}
func (s *S) M()     {}
func (s S) N() int  { return 1 }
func gen[T any](a T) {}

var fnv = func() { g02() }

func g01() int { return 1 }
func g02()     {}
func g03()     {}
func g04()     {}
func g05()     {}
func g06()     {}

type G07 int

func g08()        {}
func g09[T any]() {}

type G10 struct{}

func uPlain()         { g02() }
func uMethod(a A)     { a.g03() }
func uChain(a A)      { a.b.g03() }
func uGo()            { go g04() }
func uDefer()         { defer g05() }
func uLiteral()       { func() { g06() }() }
func uConversion()    { G07(1) }
func uParenthesised() { (g08)() }
func uGeneric()       { g09[int]() }
func uComposite()     { _ = G10{} }
func (s *S) uOwn()    { s.M() }

func callForms(i int) {
	one[int]()
	one[pkg.T]()
	one[[]int]()
	one[int, string]()
	(one)()
	table[0]()
	table["key"]()
	one[*pkg.T]()
	table[-i]()
	table[!ok]()
	one[(T)]()
	table[*ptr()]()
	table[next().index]()
}

func qualifiedGeneric() {
	pkg.one[int]()
	pkg.one[*pkg.T]()
	pkg.one[int, string]()
	pkg.table[-i]()
	pkg.table[!ok]()
	pkg.table[*ptr()]()
	pkg.table[next().index]()
}

func parenthesised() {
	(pkg.one)()
	(s.M)()
}

var zed, abc = one()

type AliasFunc[T any] = func(T)
type AliasStruct[T any] = struct{ v T }
type AliasIface[T any] = interface{ AM() }
type AliasOther[T any] = []T
type (
	AliasNamed[T any] = G[T]
	AliasPlain        = func()
)
