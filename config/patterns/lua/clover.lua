-- NectarPilot clean-room pattern: Clover Field.
-- Octagonal loop built from eight short aligned walks.
-- @Settings {"position": "center", "yaw": 3, "pitch": 22, "length": 16, "width": 16, "repetitions": 3, "seconds": 10}

SetName("Clover Field")
SetLength(16)
SetWidth(16)
SetRepetitions(3)
SetAlignment(8)
SetYaw(3)
SetPitch(22)

local ring = {
    Direction.Forward,
    { Direction.Forward, Direction.Right },
    Direction.Right,
    { Direction.Backward, Direction.Right },
    Direction.Backward,
    { Direction.Backward, Direction.Left },
    Direction.Left,
    { Direction.Forward, Direction.Left },
}

for lap = 1, Pattern.Repetitions do
    Status(string.format("clover lap %d/%d", lap, Pattern.Repetitions))
    for _, direction in ipairs(ring) do
        if Pattern.Interrupt then
            break
        end
        WalkAlign(direction, Pattern.Length / 8)
        Sleep(25)
    end
    SleepAlign(100)
end

Status("clover complete")
