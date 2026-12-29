-- NectarPilot clean-room pattern: Pumpkin Patch.
-- Grid sweep that alternates direction on each repetition.
-- @Settings {"position": "bottom-left", "yaw": 7, "pitch": 14, "length": 24, "width": 18, "repetitions": 3, "backpackPercent": 88}

SetName("Pumpkin Patch")
SetLength(24)
SetWidth(18)
SetRepetitions(3)
SetAlignment(12)
SetYaw(7)
SetPitch(14)
SetShiftLock(true)

for pass = 1, Pattern.Repetitions do
    Status("pumpkin pass " .. tostring(pass))
    if pass % 2 == 1 then
        Walk(Direction.Forward, Pattern.Length)
    else
        Walk(Direction.Backward, Pattern.Length)
    end
    Sleep(90)
    SleepStuds(Pattern.Width / 4)
    WalkAlign(Direction.Right, Pattern.Width / 2)
    KeyPress(Key.E, 30)
    Jump()
end

SetShiftLock(false)
Status("pumpkin complete")
