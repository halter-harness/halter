"""An estimate with the interval around it, the shape every statistic of a result takes."""

from dataclasses import dataclass


@dataclass(frozen=True)
class Interval:
    """An estimate and the low and high edges of the interval around it, in the data's units."""

    estimate: float
    low: float
    high: float
