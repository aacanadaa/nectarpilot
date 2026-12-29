-- NectarPilot clean-room pattern: Coconut Field.
-- Back-and-forth rows with periodic shift-lock toggles.
-- @Settings {"position": "top-right", "yaw": 6, "pitch": 18, "length": 32, "width": 14, "repetitions": 3, "backpackPercent": 92}

SetName("Coconut Field")
SetLength(32)
SetWidth(14)
SetRepetitions(3)
SetAlignment(10)
SetYaw(6)
SetPitch(18)

for row = 1, Pattern.Repetitions do
    Status("coconut row " .. tostring(row))
    SetShiftLock(row % 2 == 1)
    if row % 2 == 1 then
        Walk(Direction.Forward, Pattern.Length)
    else
        Walk(Direction.Backward, Pattern.Length)
    end
    Sleep(75)
    WalkAlign({ Direction.Right, Direction.Forward }, Pattern.Alignment)
    KeyPress(Key.E, 30)
    SleepStuds(Pattern.Width / 7)
end

SetShiftLock(false)
Status("coconut complete")
