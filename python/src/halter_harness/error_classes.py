"""How the eval tool counts a trial for each Harbor error class it can end with.

Harbor gives a class it does not know a valid reward, so a new class would be counted without
anyone deciding how. This table is the eval tool's own: a job that holds a class outside it is
refused until the class is added here.
"""

from enum import StrEnum


class Counted(StrEnum):
    """How a trial counts toward an arm's score."""

    # The grader's reward counts, whether the agent finished or not.
    GRADED = "graded"
    # The agent's work is a fail, whatever the grader wrote or failed to write.
    FAILED = "failed"
    # The try says nothing about the harness. It leaves both the solved count and the total.
    LOST = "lost"
    # The trial was stopped before it ran, as when a job is cancelled. The job is not finished.
    UNFINISHED = "unfinished"


# The eval tool's own class for a grader that crashed and wrote a reward of -1, which Harbor
# passes on as a valid reward.
GRADER_CRASH = "GraderCrash"

# The eval tool's own class for a trial whose agent ended with a graded class and whose grader
# then wrote nothing. Harbor keeps only a trial's first exception, so the grader's own failure is
# not in the trial's result. A crash and a timeout look the same there, so the try is lost.
GRADER_GAVE_NO_REWARD = "GraderGaveNoReward"

COUNTED_FOR_CLASS: dict[str, Counted] = {
    # The agent ended in a way that is its own doing: the work is graded as it stands.
    "NonZeroAgentExitCodeError": Counted.GRADED,
    "AgentTimeoutError": Counted.GRADED,
    "ContextWindowExceededError": Counted.GRADED,
    "OutputTokenExceededError": Counted.GRADED,
    "ContextLengthExceededError": Counted.GRADED,
    "OutputLengthExceededError": Counted.GRADED,
    "AgentSafetyRefusalError": Counted.GRADED,
    "ContentPolicyViolationError": Counted.GRADED,
    # The model's provider failed after the agent's own retries.
    "ApiError": Counted.LOST,
    "ApiRateLimitError": Counted.LOST,
    "ApiInternalServerError": Counted.LOST,
    "ApiOverloadedError": Counted.LOST,
    "ApiConnectionClosedError": Counted.LOST,
    "ApiResponseStalledError": Counted.LOST,
    "UnknownApiError": Counted.LOST,
    "NetworkConnectionError": Counted.LOST,
    "ApiConnectionError": Counted.LOST,
    "ApiUsageLimitError": Counted.LOST,
    "UnsupportedModelParametersError": Counted.LOST,
    # The same failures under the names of litellm, which some reference harnesses use.
    "RateLimitError": Counted.LOST,
    "InternalServerError": Counted.LOST,
    "ServiceUnavailableError": Counted.LOST,
    "APIConnectionError": Counted.LOST,
    "APIError": Counted.LOST,
    "Timeout": Counted.LOST,
    "BadRequestError": Counted.LOST,
    "UnprocessableEntityError": Counted.LOST,
    "UnsupportedParamsError": Counted.LOST,
    "APIResponseValidationError": Counted.LOST,
    "BudgetExceededError": Counted.LOST,
    # The key, the model or the agent's setup was wrong.
    "AgentAuthenticationError": Counted.LOST,
    "ModelNotFoundError": Counted.LOST,
    "ApiProviderResourceNotFoundError": Counted.LOST,
    "AgentVersionTooOldError": Counted.LOST,
    "AuthenticationError": Counted.LOST,
    "PermissionDeniedError": Counted.LOST,
    "NotFoundError": Counted.LOST,
    "ServiceOperationsUnsupportedError": Counted.LOST,
    "VercelScopeError": Counted.LOST,
    "DspyImportError": Counted.LOST,
    "MissingExtraError": Counted.LOST,
    "RegradeError": Counted.LOST,
    # The adapter could not get ready to save the work at the first "done", so Halter never ran.
    "NotSaved": Counted.LOST,
    # The sandbox failed. Running out of memory can be the agent's doing, but Harbor and the
    # board count it as lost, and the veto on lost tries covers a candidate that causes more.
    "EnvironmentStartTimeoutError": Counted.LOST,
    "SandboxBuildFailedError": Counted.LOST,
    "AgentSetupTimeoutError": Counted.LOST,
    "HealthcheckError": Counted.LOST,
    "SandboxLikelyOutOfMemoryError": Counted.LOST,
    "MemoryLimitExceededError": Counted.LOST,
    "SSHAccessError": Counted.LOST,
    "GKEExecStreamClosedError": Counted.LOST,
    "GKEPodNotFoundError": Counted.LOST,
    "RuntimeRequestError": Counted.LOST,
    "AddTestsDirError": Counted.LOST,
    "DownloadVerifierDirError": Counted.LOST,
    # A grader finishes well inside its limit on a working solution, so one that runs out of time
    # is running the agent's code, and that code hangs. Running the trial again would not change it.
    "VerifierTimeoutError": Counted.FAILED,
    # The grader failed.
    "RewardFileNotFoundError": Counted.LOST,
    "RewardFileEmptyError": Counted.LOST,
    "VerifierOutputParseError": Counted.LOST,
    GRADER_CRASH: Counted.LOST,
    GRADER_GAVE_NO_REWARD: Counted.LOST,
    # Harbor counts a cancelled trial as lost. Here the job is read only after it has run.
    "CancelledError": Counted.UNFINISHED,
}
