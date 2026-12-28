"""Chance that is written down beforehand, for a check of both halves: rust/src/dice.rs draws from it the same way."""


class Luck:
    """What the app uses of Python's own random."""
    def __init__(self, rolls):
        self.rolls, self.at = rolls, 0

    def random(self):
        self.at += 1
        return self.rolls[(self.at - 1) % len(self.rolls)]

    def uniform(self, low, high):
        return low + (high - low) * self.random()

    def randint(self, low, high):
        return low + int(self.random() * (high - low + 1))

    def choice(self, of):
        return of[int(self.random() * len(of))]

    def choices(self, of, weights=None, k=1):
        if weights is None:
            return [self.choice(of)]
        if sum(weights) <= 0:
            raise ValueError("Total of weights must be greater than zero")
        mark, total = self.random() * sum(weights), 0
        return [next((o for o, w in zip(of, weights) if mark < (total := total + w)), of[-1])]
