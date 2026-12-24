"""Every check of the shop. Prints one line for each, and ends with 1 when one failed."""

import sys

from api import public
from shop import catalogue, customers, orders, prices, reports, stock

failed = 0


def check(what, found, expected):
    """Print whether something is as it should be."""
    global failed
    ok = found == expected
    failed += not ok
    print(f"{'ok    ' if ok else 'FAILED'} {what}: {found!r}" + ("" if ok else f", not {expected!r}"))


shelves = stock.full_shelves()
for name in catalogue.names():
    one = prices.price_of(name)
    check(f"public price of {name}", public.price(name), one)
    check(f"200 of {name} for the price of 180", prices.price_of_many(name, 200), one * 180)
    check(f"count of {name} at {stock.place_of(shelves, name)}", public.in_stock(shelves, name), 50)

book = orders.new_book(shelves)
first = public.place_order(book, "ada", {"brass hinge 35 mm": 2, "oak hook 20 mm": 10})
second = public.place_order(book, "ben", {"steel latch 80 mm": 1})
check("total of the first order", public.total(first), 5040)
check("total of the second order", public.total(second), 935)
check("takings", reports.takings_line(book), "2 orders, $59.75")
check("best customer", reports.best_customer(book), "ada")
orders.cancel(book, 1)
check("takings after a cancel", reports.takings(book), 935)
check("stock after a cancel", public.in_stock(shelves, "oak hook 20 mm"), 50)
ada = customers.new_customer(" Ada Bell", "Ada@Example.com ", "2026-03-01")
check("customer by email", customers.find_customer([ada], "ada@example.com"), ada)
check("initials", customers.initials(ada), "AB")

print(f"{failed} failed")
sys.exit(1 if failed else 0)
