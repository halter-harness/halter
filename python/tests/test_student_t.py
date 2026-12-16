"""Check Student's t percentiles against printed values and the t interval against hand work."""

import math
import random

import pytest
from made_up_runs import pass_rate_differences, same_build_run

from halter_harness.student_t import t_interval, t_percentile

# The 95th percentile for 1 to 134 degrees of freedom, from SciPy 1.18.1's stats.t.ppf, to 12
# places. 134 is one fewer than the held-out split's 135 tasks.
NINETY_FIFTH_PERCENTILE = [
    6.313751514675,
    2.919985580354,
    2.353363434802,
    2.131846786327,
    2.015048373333,
    1.943180280515,
    1.894578605090,
    1.859548037531,
    1.833112932656,
    1.812461122812,
    1.795884818704,
    1.782287555649,
    1.770933395987,
    1.761310135775,
    1.753050355693,
    1.745883676276,
    1.739606726075,
    1.734063606618,
    1.729132811521,
    1.724718242921,
    1.720742902812,
    1.717144374380,
    1.713871527747,
    1.710882079909,
    1.708140761252,
    1.705617919759,
    1.703288445722,
    1.701130934266,
    1.699127026533,
    1.697260886594,
    1.695518782546,
    1.693888748384,
    1.692360309030,
    1.690924255187,
    1.689572457780,
    1.688297714117,
    1.687093619596,
    1.685954460167,
    1.684875121711,
    1.683851013336,
    1.682878002133,
    1.681952357468,
    1.681070703203,
    1.680229976572,
    1.679427392652,
    1.678660413557,
    1.677926721642,
    1.677224196124,
    1.676550892617,
    1.675905025163,
    1.675284950425,
    1.674689153726,
    1.674116236703,
    1.673564906352,
    1.673033965290,
    1.672522303076,
    1.672028888461,
    1.671552762455,
    1.671093032104,
    1.670648864905,
    1.670219483774,
    1.669804162512,
    1.669402221707,
    1.669013025024,
    1.668635975848,
    1.668270514228,
    1.667916114107,
    1.667572280797,
    1.667238548669,
    1.666914479056,
    1.666599658329,
    1.666293696132,
    1.665996223771,
    1.665706892734,
    1.665425373323,
    1.665151353405,
    1.664884537258,
    1.664624644507,
    1.664371409137,
    1.664124578590,
    1.663883912923,
    1.663649184029,
    1.663420174919,
    1.663196679049,
    1.662978499702,
    1.662765449409,
    1.662557349413,
    1.662354029167,
    1.662155325870,
    1.661961084030,
    1.661771155062,
    1.661585396903,
    1.661403673665,
    1.661225855297,
    1.661051817277,
    1.660881440325,
    1.660714610123,
    1.660551217066,
    1.660391156017,
    1.660234326085,
    1.660080630412,
    1.659929975970,
    1.659782273380,
    1.659637436729,
    1.659495383407,
    1.659356033947,
    1.659219311881,
    1.659085143596,
    1.658953458203,
    1.658824187414,
    1.658697265422,
    1.658572628788,
    1.658450216340,
    1.658329969068,
    1.658211830031,
    1.658095744269,
    1.657981658713,
    1.657869522111,
    1.657759284943,
    1.657650899355,
    1.657544319087,
    1.657439499407,
    1.657336397049,
    1.657234970151,
    1.657135178203,
    1.657036981991,
    1.656940343542,
    1.656845226081,
    1.656751593982,
    1.656659412719,
    1.656568648833,
    1.656479269882,
    1.656391244409,
    1.656304541901,
]

# The 97.5th percentile for 1 to 30 degrees of freedom as a printed table gives it, to 3 places.
PRINTED_NINETY_SEVEN_AND_A_HALF = [
    12.706, 4.303, 3.182, 2.776, 2.571, 2.447, 2.365, 2.306, 2.262, 2.228,
    2.201, 2.179, 2.160, 2.145, 2.131, 2.120, 2.110, 2.101, 2.093, 2.086,
    2.080, 2.074, 2.069, 2.064, 2.060, 2.056, 2.052, 2.048, 2.045, 2.042,
]  # fmt: skip


def test_the_ninety_fifth_percentile_matches_the_table_for_1_to_134_degrees_of_freedom() -> None:
    assert len(NINETY_FIFTH_PERCENTILE) == 134
    for degrees, expected in enumerate(NINETY_FIFTH_PERCENTILE, start=1):
        assert t_percentile(0.95, degrees) == pytest.approx(expected, rel=1e-11, abs=0), degrees


def test_the_ninety_seven_and_a_half_percentile_matches_the_printed_table() -> None:
    for degrees, expected in enumerate(PRINTED_NINETY_SEVEN_AND_A_HALF, start=1):
        assert round(t_percentile(0.975, degrees), 3) == expected, degrees


@pytest.mark.parametrize(
    ("probability", "degrees", "expected"),
    [(0.995, 1, 63.657), (0.995, 10, 3.169), (0.9995, 30, 3.646), (0.6, 5, 0.267)],
)
def test_other_percentiles_match_the_printed_table(
    probability: float, degrees: int, expected: float
) -> None:
    assert round(t_percentile(probability, degrees), 3) == expected


def test_a_percentile_below_the_middle_is_the_mirror_of_the_one_above() -> None:
    assert t_percentile(0.05, 10) == -t_percentile(0.95, 10)
    assert t_percentile(0.5, 10) == 0.0


def test_a_percentile_a_hair_above_the_middle_is_a_hair_above_zero() -> None:
    # Near zero, x = n / (n + t^2) rounds to 1, so the tail has to be worked out on its own.
    assert t_percentile(0.5000001, 5) == pytest.approx(2.6343055224e-07, rel=1e-8)


@pytest.mark.parametrize("probability", [0.0, 1.0, -0.1, 1.5])
def test_a_probability_outside_the_distribution_is_refused(probability: float) -> None:
    with pytest.raises(ValueError, match=f"not {probability}$"):
        t_percentile(probability, 5)


@pytest.mark.parametrize("degrees", [0, -1])
def test_fewer_than_one_degree_of_freedom_is_refused(degrees: int) -> None:
    with pytest.raises(ValueError, match="degrees of freedom"):
        t_percentile(0.95, degrees)


def test_the_interval_matches_an_example_worked_by_hand() -> None:
    # Mean 3. Sample variance (4 + 1 + 0 + 1 + 4) / 4 = 2.5. Standard error sqrt(2.5 / 5).
    # The 95th percentile for 4 degrees of freedom is 2.131846786327 from the table above.
    half_width = 2.131846786327 * math.sqrt(2.5 / 5)
    interval = t_interval([1.0, 2.0, 3.0, 4.0, 5.0], 90)
    assert interval.estimate == 3.0
    assert interval.low == pytest.approx(3.0 - half_width, rel=1e-12)
    assert interval.high == pytest.approx(3.0 + half_width, rel=1e-12)


def test_a_ninety_five_percent_interval_uses_the_ninety_seven_and_a_half_percentile() -> None:
    interval = t_interval([0.0, 1.0, 1.0, 0.0], 95)
    # Mean 0.5, sample variance 1/3, standard error sqrt(1/12), t 3.182 for 3 degrees of freedom.
    assert interval.high - interval.estimate == pytest.approx(
        t_percentile(0.975, 3) * math.sqrt(1 / 12), rel=1e-12
    )
    assert round(t_percentile(0.975, 3), 3) == 3.182


def test_with_every_difference_at_zero_the_interval_is_a_point_at_zero() -> None:
    interval = t_interval([0.0] * 67, 90)
    assert (interval.estimate, interval.low, interval.high) == (0.0, 0.0, 0.0)


def test_a_candidate_that_solves_more_on_every_task_lies_above_zero_and_the_swap_below() -> None:
    differences = [1 / 3, 2 / 3, 1 / 3, 1.0, 1 / 3, 2 / 3]
    candidate_better = t_interval(differences, 90)
    swapped = t_interval([-difference for difference in differences], 90)
    assert candidate_better.low > 0
    assert swapped.estimate == -candidate_better.estimate
    assert swapped.low == pytest.approx(-candidate_better.high, rel=1e-15)
    assert swapped.high == pytest.approx(-candidate_better.low, rel=1e-15)
    assert swapped.high < 0


def test_the_mean_does_not_depend_on_the_order_of_the_values() -> None:
    values = [0.1, 0.2, 0.3, -0.7, 1e-17, 0.1]
    assert t_interval(values, 90) == t_interval(list(reversed(values)), 90)


@pytest.mark.parametrize(
    ("values", "level"),
    [([1.0], 90), ([], 90), ([1.0, 2.0], 0), ([1.0, 2.0], 100), ([1.0, 2.0], -5)],
)
def test_an_interval_with_too_few_values_or_a_bad_level_is_refused(
    values: list[float], level: int
) -> None:
    with pytest.raises(ValueError):
        t_interval(values, level)


def test_two_values_and_levels_of_1_and_99_percent_are_accepted() -> None:
    # With 1 degree of freedom t is a Cauchy variable, whose percentile at p is tan((p - 1/2) pi).
    narrow = t_interval([0.0, 2.0], 1)
    assert narrow.high - narrow.estimate == pytest.approx(math.tan(0.005 * math.pi), rel=1e-10)
    wide = t_interval([0.0, 2.0], 99)
    assert wide.high - wide.estimate == pytest.approx(math.tan(0.495 * math.pi), rel=1e-10)


def test_the_interval_keeps_between_3_and_7_percent_of_comparisons_with_no_real_difference() -> (
    None
):
    generator = random.Random(20261216)
    kept = sum(
        t_interval(pass_rate_differences(same_build_run(generator, 67, 3)), 90).low > 0
        for _ in range(2000)
    )
    assert 60 <= kept <= 140, kept
