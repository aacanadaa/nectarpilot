-- NectarPilot clean-room pattern: Cactus Field.
-- Wide horizontal rows with async alignment hops between rows.
-- @Settings {"position": "bottom-right", "yaw": 6, "pitch": 12, "length": 30, "width": 16, "repetitions": 2, "backpackPercent": 90}

SetName("Cactus Field")
SetLength(30)
SetWidth(16)
SetRepetitions(2)
SetAlignment(14)
SetYaw(6)
SetPitch(12)
SetShiftLock(true)

for row = 1, Pattern.Repetitions do
    Status(string.format("cactus row %d/%d", row, Pattern.Repetitions))
    Walk(Direction.Right, Pattern.Length)
    SleepAlign(120)
    SetYaw((Pattern.Iteration + row) % 8)
    WalkAsync(Direction.Left, Pattern.Length)
    WalkAlign(Direction.Backward, Pattern.Width / 2)
    KeyPress(Key.E, 35)
    Sleep(60)
end

Jump()
SetShiftLock(false)
Status("cactus complete")
