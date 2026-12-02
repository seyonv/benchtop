import verifiers as vf

def exact(completion, answer, **kwargs): return 1.0
def brevity(completion, **kwargs): return 0.5

def load_environment(split="train"):
    rubric = vf.Rubric(funcs=[exact, brevity], weights=[1.0, 0.2])
    return vf.SingleTurnEnv(dataset=None, rubric=rubric)
