"""Tests for naming what a line of a source file stands in."""

import pytest

from halter_harness.enclosing_names import Span, name_at, spans

RUBY = """module Shop
  class Cart
    LIMIT = 4
    def add(item)
      @items << item
    end
    def self.empty
      new
    end
  end
end
"""
PYTHON = """LIMIT = 4
class Cart:
    @cached
    def add(self, item):
        def check():
            return item
        return check()
"""
GO = """package shop
type Cart struct {
	items []string
}
func (c *Cart) Add(item string) {
	c.items = nil
}
func (s Set[T]) Has(item T) bool {
	return true
}
func New() *Cart {
	return nil
}
"""
RUST = """mod shop {
    struct Cart { items: u8 }
    impl Cart {
        fn add(&self) {
            todo!()
        }
    }
    impl fmt::Display for Cart {
        fn fmt(&self) {}
    }
}
"""
JAVASCRIPT = """class Cart {
  add(item) {
    return item;
  }
}
const total = (cart) => {
  const count = 1;
  return count;
};
function* each() {
  yield 1;
}
exports.sum = function () {
  return 2;
};
const shop = {
  apply: function () {
    return 3;
  },
  limit: 4,
};
class Till {
  #open = () => {
    return 5;
  };
}
"""


@pytest.mark.parametrize(
    ("ending", "source", "line", "name"),
    [
        (".rb", RUBY, 3, "Shop.Cart"),
        (".rb", RUBY, 5, "Shop.Cart.add"),
        (".rb", RUBY, 8, "Shop.Cart.empty"),
        (".rb", RUBY, 11, "Shop"),
        (".py", PYTHON, 1, None),
        (".py", PYTHON, 6, "Cart.add.check"),
        (".py", PYTHON, 7, "Cart.add"),
        (".go", GO, 3, "Cart"),
        (".go", GO, 6, "Cart.Add"),
        (".go", GO, 9, "Set.Has"),
        (".go", GO, 12, "New"),
        (".rs", RUST, 2, "shop.Cart"),
        (".rs", RUST, 5, "shop.Cart.add"),
        (".rs", RUST, 9, "shop.Cart.fmt"),
        (".js", JAVASCRIPT, 3, "Cart.add"),
        (".mjs", JAVASCRIPT, 7, "total"),
        (".cjs", JAVASCRIPT, 11, "each"),
        (".js", JAVASCRIPT, 14, "exports.sum"),
        (".js", JAVASCRIPT, 18, "apply"),
        (".js", JAVASCRIPT, 20, None),
        (".js", JAVASCRIPT, 24, "Till.#open"),
        (".txt", PYTHON, 6, None),
    ],
)
def test_a_line_has_the_name_of_all_that_it_stands_in(
    ending: str, source: str, line: int, name: str | None
) -> None:
    assert name_at(spans(ending, source.encode()), line) == name


def test_a_variable_that_holds_no_function_names_nothing() -> None:
    assert spans(".js", b"const limit = {\n  most: 4,\n};\nlet later;\n") == []


def test_what_has_no_name_or_one_on_several_lines_is_passed_over() -> None:
    nameless = b"export default class {\n  run() {\n    return 1;\n  }\n}\n"
    assert spans(".js", nameless) == [Span(2, 4, "run")]
    assert spans(".js", b"exports\n  .sum = function () {\n  return 2;\n};\n") == []


def test_a_file_that_is_cut_off_still_names_what_is_whole() -> None:
    found = spans(".py", b"def add(item):\n    return item\n\ndef broken(\n")
    assert Span(1, 2, "add") in found


def test_code_nested_deeper_than_python_calls_itself_is_read() -> None:
    deep = b"function outer() {\n" + b"[" * 3000 + b"]" * 3000 + b"\n}\n"
    assert name_at(spans(".js", deep), 2) == "outer"
