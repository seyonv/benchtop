import verifiers.v1 as vf


class MiniData(vf.TaskData):
    answer: str = ""


class MiniTask(vf.Task[MiniData, vf.State, vf.TaskConfig]):
    @classmethod
    def toolsets(cls, config): return []

    @vf.metric
    async def length(self, trace): return 1.0

    @vf.reward(weight=0.75)
    async def correct(self, trace): return 1.0

    @vf.reward
    async def polite(self, trace): return 1.0


class MiniConfig(vf.TasksetConfig):
    pass


class MiniTaskset(vf.Taskset[MiniTask, MiniConfig]):
    def load(self):
        for i in range(3):
            yield MiniTask(MiniData(prompt=f"What is {i}+{i}?", answer=str(2*i), name=f"sum-{i}"), self.config.task)
