"""Compare a record's profile with a profile file the way the binary would have applied it."""

import copy
import tomllib

from made_up_experiment import PROFILE_TOML, RECORDED_PROFILE

from halter_harness.profile_match import profile_as_applied, profile_differences


def profile_file() -> dict:
    return tomllib.loads(PROFILE_TOML)


def test_a_record_of_the_same_profile_has_no_differences() -> None:
    assert profile_differences(RECORDED_PROFILE, profile_file()) == []


def test_each_differing_field_is_named_by_its_path() -> None:
    recorded = copy.deepcopy(RECORDED_PROFILE)
    recorded["model"]["effort"] = "high"
    recorded["price_usd_per_million_tokens"]["output"] = 2.5
    recorded["extra"] = 1
    recorded["model"]["provider"] = "anthropic"
    assert profile_differences(recorded, profile_file()) == [
        "extra",
        "model.effort",
        "model.provider",
        "price_usd_per_million_tokens.output",
    ]


def test_a_field_only_the_file_has_is_named() -> None:
    planned = profile_file()
    planned["model"]["effort"] = "low"
    assert profile_differences(RECORDED_PROFILE, planned) == ["model.effort"]


def test_a_missing_max_output_tokens_is_the_binarys_64000_and_no_other() -> None:
    assert profile_as_applied(profile_file())["model"]["max_output_tokens"] == 64_000
    recorded = copy.deepcopy(RECORDED_PROFILE)
    recorded["model"]["max_output_tokens"] = 32_000
    assert profile_differences(recorded, profile_file()) == ["model.max_output_tokens"]


def test_a_stated_max_output_tokens_is_kept() -> None:
    planned = profile_file()
    planned["model"]["max_output_tokens"] = 8_000
    assert profile_as_applied(planned)["model"]["max_output_tokens"] == 8_000


def test_a_context_table_fills_what_it_leaves_out_from_the_window() -> None:
    planned = profile_file()
    planned["context"] = {"keep_results": 4}
    assert profile_as_applied(planned)["context"] == {
        "clear_at_tokens": 160_000,
        "keep_results": 4,
        "clear_at_least_tokens": 20_000,
    }


def test_a_context_table_with_every_value_keeps_them() -> None:
    planned = profile_file()
    given = {"clear_at_tokens": 9, "keep_results": 8, "clear_at_least_tokens": 7}
    planned["context"] = dict(given)
    assert profile_as_applied(planned)["context"] == given


def test_a_profile_without_a_context_table_gets_none() -> None:
    assert "context" not in profile_as_applied(profile_file())


def test_a_context_table_without_a_window_is_left_as_it_is() -> None:
    planned = profile_file()
    del planned["model"]["window_tokens"]
    planned["context"] = {"keep_results": 4}
    assert profile_as_applied(planned)["context"] == {"keep_results": 4}


def test_a_compaction_table_is_on_unless_it_says_otherwise() -> None:
    planned = profile_file()
    planned["compaction"] = {"limit_tokens": 51_200}
    assert profile_as_applied(planned)["compaction"] == {"on": True, "limit_tokens": 51_200}
    planned["compaction"] = {"on": False}
    assert profile_as_applied(planned)["compaction"] == {"on": False}
    assert "compaction" not in profile_as_applied(profile_file())


def test_applying_defaults_leaves_the_file_unchanged() -> None:
    planned = profile_file()
    planned["context"] = {}
    before = copy.deepcopy(planned)
    profile_as_applied(planned)
    assert planned == before


def test_numbers_match_by_value_but_never_a_truth_value() -> None:
    recorded = copy.deepcopy(RECORDED_PROFILE)
    recorded["price_usd_per_million_tokens"]["input"] = 1
    planned = profile_file()
    planned["price_usd_per_million_tokens"]["input"] = 1.0
    assert profile_differences(recorded, planned) == []
    recorded["price_usd_per_million_tokens"]["input"] = True
    assert profile_differences(recorded, planned) == ["price_usd_per_million_tokens.input"]
    recorded["price_usd_per_million_tokens"]["input"] = "1"
    assert profile_differences(recorded, planned) == ["price_usd_per_million_tokens.input"]


def test_a_table_against_a_plain_value_differs() -> None:
    recorded = copy.deepcopy(RECORDED_PROFILE)
    recorded["model"] = "example-model-1"
    assert profile_differences(recorded, profile_file()) == ["model"]


def test_false_and_true_differ() -> None:
    assert profile_differences({"flag": False}, {"flag": True}) == ["flag"]
    assert profile_differences({"flag": True}, {"flag": True}) == []


def test_an_empty_context_table_takes_the_binarys_whole_number_shares() -> None:
    planned = profile_file()
    planned["model"]["window_tokens"] = 123_457
    planned["context"] = {}
    # The binary divides whole numbers and drops the remainder: 80% is 98,765 and 10% 12,345.
    assert profile_as_applied(planned)["context"] == {
        "clear_at_tokens": 98_765,
        "keep_results": 10,
        "clear_at_least_tokens": 12_345,
    }


def test_two_different_texts_differ_whichever_sorts_first() -> None:
    recorded = copy.deepcopy(RECORDED_PROFILE)
    recorded["model"]["id"] = "example-model-2"
    assert profile_differences(recorded, profile_file()) == ["model.id"]
    recorded["model"]["id"] = "example-model-0"
    assert profile_differences(recorded, profile_file()) == ["model.id"]


def test_true_and_false_differ_whichever_is_recorded() -> None:
    assert profile_differences({"flag": True}, {"flag": False}) == ["flag"]
    assert profile_differences({"flag": False}, {"flag": True}) == ["flag"]


def test_a_record_with_the_finish_check_matches_only_a_file_that_turns_it_on() -> None:
    recorded = copy.deepcopy(RECORDED_PROFILE)
    recorded["guards"] = {"finish_check": True}
    planned = profile_file()
    planned["guards"] = {"finish_check": True}
    assert profile_differences(recorded, planned) == []
    assert profile_differences(recorded, profile_file()) == ["guards"]
    planned["guards"] = {"finish_check": False}
    assert profile_differences(recorded, planned) == ["guards.finish_check"]


def test_an_empty_guards_table_leaves_the_finish_check_off() -> None:
    planned = profile_file()
    planned["guards"] = {}
    assert profile_as_applied(planned)["guards"] == {"finish_check": False}
    recorded = copy.deepcopy(RECORDED_PROFILE)
    recorded["guards"] = {"finish_check": False}
    assert profile_differences(recorded, planned) == []
    assert "guards" not in profile_as_applied(profile_file())
