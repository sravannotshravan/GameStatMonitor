# Contributing

Thanks for helping out. Bug reports, test results and code are all welcome.

## Report a bug

Open an issue with:

- your Windows version, CPU, GPU and number of screens
- the game, and whether it uses anti-cheat
- what you expected and what happened, with a screenshot if you can

Check screenshots for anything private first.

## Test on hardware we don't have

The app was developed on one laptop with an NVIDIA RTX 4060 and an AMD Radeon 890M. Results from Intel GPUs, desktop AMD cards, single-screen PCs and Windows 10 are especially useful.

## Change the code

1. Build and run the tests: [Build it yourself](README.md#build-it-yourself).
2. Read [CLAUDE.md](CLAUDE.md). It covers where things are, the rules that must hold and what a pull request needs. It's written for people as well as AI coding agents.
3. For a bigger change, open an issue first so we can agree on the approach.

Two rules matter most: the app never touches the game or works around anti-cheat, and it stays offline unless someone presses **Check for updates**.

By contributing, you agree that your work is shared under the [MIT licence](LICENSE).
