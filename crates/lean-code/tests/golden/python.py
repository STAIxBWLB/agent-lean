X = 1
typed: int = 2
only: str
a, b = 1, 2
X += 1
X = 3


class C(Base):
    attr = 1
    field: int = 2
    bare: str

    def method(self):
        self.local = 1

    async def later(self): pass

    @property
    def prop(self): return 1

    class Inner:
        def deep(self): pass


def f():
    local = 1
    LOCAL: int = 2
    def nested(): pass
    class InF: pass


async def af(): pass


@dec
def decorated(): pass


@dec(1)
class Decorated: pass


L = lambda x: x
if True:
    COND = 1
    def conditional(): pass
try:
    import fast
except ImportError:
    fast = None


def p01(): pass
def p02(): pass
def p03(): pass
def p04(): pass
def p05(): pass
class P06: pass
def p07(): pass
def p08(): pass
def p09(): pass
def p10(): pass


def u_plain(): p01()
def u_method(x): x.p02()
def u_chain(x): x.y.p03()
def u_value(): run(p04)
@p05
def u_decorated(): pass
@p05()
def u_decorated_call(): pass
def u_class(): P06()
p07()
class U:
    x = p08()
    def u_self(self):
        self.p10()
        l = lambda: p09()


# Where an assignment is a definition.
if one:
    in_if = 1
    pair_a, pair_b = 1, 2
    if two:
        in_nested_if = 1
else:
    in_else = 1
try:
    in_try = 1
except ValueError:
    in_except = 1
finally:
    in_finally = 1
try:
    pass
except* ValueError:
    in_except_star = 1
for step in one():
    in_for = 1
with two() as held:
    in_with = 1
chain_a = chain_b = 1
left_a, left_b = 1, 2


class Fields:
    plain = 1
    typed: int = 1
    made = lambda self: one()
    if one:
        typed_in_if: int = 1


zed, abc = one()


class Held(str, enum.Enum):
    """The value of a member may be a call."""

    HELD = enum.auto()
    held_too = also = 2
    left, right = 1, 2
    held_by = lambda: 0
    if left:
        HELD_IF = 3


class NotHeld(Enumeration, metaclass=Enum):
    NOT_HELD = 1


# A bare `raise` is a call of a class, not of a value.
import errs
from errs import Imported as Renamed


def r_class(e): raise P06 from e
def r_import(): raise Renamed
def r_module(): raise errs.Dotted
def r_called(): raise P06()
class R:
    def r_method(self): raise P06
def r_parameter(P06): raise P06
def r_assigned():
    P06 = one()
    raise P06
def r_caught():
    try: pass
    except ValueError as P06: raise P06
def r_instance(err): raise err
def r_builtin(): raise ValueError
def r_own(self): raise self.P06
