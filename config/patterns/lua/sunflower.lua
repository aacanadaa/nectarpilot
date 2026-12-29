-- NectarPilot clean-room pattern: Sunflower Field.
-- Tall vertical sweeps around the sunflower patch with a gentle return.
-- @Settings {"position": "bottom", "yaw": 5, "pitch": 24, "length": 34, "width": 12, "repetitions": 2, "walkReturn": true}

SetName("Sunflower Field")
SetLength(34)
SetWidth(12)
SetRepetitions(2)
SetAlignment(15)
SetYaw(5)
SetPitch(24)
SetShiftLock(true)

for sweep = 1, Pattern.Repetitions do
    Status(string.format("sunflower sweep %d/%d", sweep, Pattern.Repetitions))
    Walk(Direction.Forward, Pattern.Length)
    KeyPress(Key.E, 35)
    Sleep(110)
    WalkAsync(Direction.Left, Pattern.Width / 4)
    Walk(Direction.Backward, Pattern.Length)
    SleepAlign(80)
    SetYaw((sweep + 4) % 8)
end

WalkAlign(Direction.Right, Pattern.Alignment)
SetShiftLock(false)
Status("sunflower complete")
