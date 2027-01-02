"""What a customer has put in their cart."""

from dataclasses import dataclass, field


@dataclass
class Cart:
    """The items of one customer, each with its price."""

    items: list[tuple[str, float]] = field(default_factory=list)

    def add(self, name: str, price: float) -> None:
        """Puts one item in the cart."""
        self.items.append((name, price))

    def sum(self) -> float:
        return sum(price for _, price in self.items)
