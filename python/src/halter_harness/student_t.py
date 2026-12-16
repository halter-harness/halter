"""Student's t distribution: its percentiles and the t interval around a mean.

Written out here so the package needs no SciPy. Every sum uses `math.fsum`, which gives the same
total whatever the order, so the checker reaches the same numbers on another machine.
"""

import functools
import math
from collections.abc import Sequence

from halter_harness.interval import Interval

# The fraction converges within 53 steps for every percentile from 1 to 10**6 degrees of freedom.
_MOST_STEPS = 300
_SMALLEST = 1e-300
# A few float gaps above 1, so a product that settles one gap below 1 still counts as converged.
_CLOSE_ENOUGH = 1e-15


# The relabelling check asks for the same percentile thousands of times.
@functools.cache
def t_percentile(probability: float, degrees_of_freedom: int) -> float:
    """Return the t value below which `probability` of the distribution lies.

    Raises ValueError when the probability is not strictly between 0 and 1 or the degrees of
    freedom are below 1. ArithmeticError would mean a bug here: the series this rests on
    converged within 53 steps at every probability tried, from 1 to 10**6 degrees of freedom.
    """
    if not 0.0 < probability < 1.0:
        raise ValueError(f"probability must lie strictly between 0 and 1, not {probability}")
    if degrees_of_freedom < 1:
        raise ValueError(f"degrees of freedom must be 1 or more, not {degrees_of_freedom}")
    if probability == 0.5:
        return 0.0
    if probability < 0.5:
        return -t_percentile(1.0 - probability, degrees_of_freedom)
    high = 1.0
    while _t_below(high, degrees_of_freedom) < probability:
        high *= 2.0
    low = 0.0
    # Halve the bracket until no float lies between its edges, so the answer is as exact as a
    # float allows and does not depend on a tolerance.
    while True:
        middle = (low + high) / 2.0
        if middle in (low, high):
            return high
        if _t_below(middle, degrees_of_freedom) < probability:
            low = middle
        else:
            high = middle


def t_interval(values: Sequence[float], level_percent: int) -> Interval:
    """Return the mean of the values with its two-sided t interval at the given level.

    The interval is the mean plus and minus t times the sample standard deviation over the square
    root of the count, with t the percentile at (100 + level) / 200 for one fewer degrees of
    freedom than values. Raises ValueError for fewer than two values or a level outside 1 to 99.
    """
    if len(values) < 2:
        raise ValueError(f"a t interval needs at least two values, not {len(values)}")
    if not 0 < level_percent < 100:
        raise ValueError(f"the level must be a percentage from 1 to 99, not {level_percent}")
    count = len(values)
    mean = math.fsum(values) / count
    variance = math.fsum((value - mean) ** 2 for value in values) / (count - 1)
    t = t_percentile((100 + level_percent) / 200, count - 1)
    half_width = t * math.sqrt(variance) / math.sqrt(count)
    return Interval(estimate=mean, low=mean - half_width, high=mean + half_width)


def _t_below(t: float, degrees_of_freedom: int) -> float:
    """Return the share of the distribution below a t above zero."""
    total = degrees_of_freedom + t * t
    # Both shares are worked out directly: 1 - x would lose every digit when t is near zero.
    x = degrees_of_freedom / total
    rest = t * t / total
    return 1.0 - 0.5 * _regularized_beta(x, rest, degrees_of_freedom / 2.0, 0.5)


def _regularized_beta(x: float, rest: float, a: float, b: float) -> float:
    """Return the regularized incomplete beta function I_x(a, b), given x and 1 - x above 0."""
    log_front = (
        math.lgamma(a + b) - math.lgamma(a) - math.lgamma(b) + a * math.log(x) + b * math.log(rest)
    )
    # The continued fraction converges fast only below this point; above it, use the mirror
    # identity I_x(a, b) = 1 - I_(1-x)(b, a).
    if x < (a + 1.0) / (a + b + 2.0):
        return math.exp(log_front) * _beta_fraction(x, a, b) / a
    return 1.0 - math.exp(log_front) * _beta_fraction(rest, b, a) / b


def _beta_fraction(x: float, a: float, b: float) -> float:
    """Return the continued fraction of the incomplete beta function, by Lentz's method."""
    c = 1.0
    d = 1.0 - (a + b) * x / (a + 1.0)
    d = 1.0 / (d if abs(d) > _SMALLEST else _SMALLEST)
    fraction = d
    for step in range(1, _MOST_STEPS + 1):
        twice = 2 * step
        for numerator in (
            step * (b - step) * x / ((a + twice - 1.0) * (a + twice)),
            -(a + step) * (a + b + step) * x / ((a + twice) * (a + twice + 1.0)),
        ):
            d = 1.0 + numerator * d
            d = 1.0 / (d if abs(d) > _SMALLEST else _SMALLEST)
            c = 1.0 + numerator / c
            c = c if abs(c) > _SMALLEST else _SMALLEST
            fraction *= d * c
        if abs(d * c - 1.0) < _CLOSE_ENOUGH:
            return fraction
    raise ArithmeticError(f"the incomplete beta fraction did not converge for x={x}, a={a}, b={b}")
