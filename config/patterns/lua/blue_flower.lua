-- NectarPilot clean-room pattern: Blue Flower.
-- Circles three blue flowers with a yaw-based ring and short settling sleeps.
-- @Settings {"position": "center", "yaw": 4, "pitch": 20, "length": 20, "width": 8, "repetitions": 3, "backpackPercent": 80}

SetName("Blue Flower")
SetLength(20)
SetWidth(8)
SetRepetitions(3)
SetAlignment(10)
SetPitch(20)
SetShiftLock(true)

local petals = {
    Direction.Forward,
    Direction.Right,
    Direction.Backward,
    Direction.Left,
}

for i = 1, Pattern.Repetitions do
    Status(string.format("blue flower loop %d/%d", i, Pattern.Repetitions))
    SetYaw((Pattern.Iteration + i) % 8)
    for _, dir in ipairs(petals) do
        WalkAlign(dir, Pattern.Length / 4)
        Sleep(60)
    end
    SleepStuds(Pattern.Width / 4)
    KeyPress(Key.E, 30)
end

SetShiftLock(false)
Status("blue flower complete")
