-- NectarPilot clean-room pattern: Pepper Patch.
-- Small pentagon loop around the patch with alternating yaw steps.
-- @Settings {"position": "top-left", "yaw": 2, "pitch": 15, "length": 18, "width": 9, "repetitions": 3, "backpackPercent": 75}

SetName("Pepper Patch")
SetLength(18)
SetWidth(9)
SetRepetitions(3)
SetAlignment(9)
SetYaw(2)
SetPitch(15)

local yaw_cycle = { 2, 3, 4, 5, 6 }

for i = 1, Pattern.Repetitions do
    Status(string.format("pepper pass %d/%d", i, Pattern.Repetitions))
    for step, yaw in ipairs(yaw_cycle) do
        SetYaw(yaw)
        if step % 2 == 0 then
            Walk(Direction.Forward, Pattern.Length / 5)
        else
            Walk(Direction.Left, Pattern.Length / 5)
        end
        Sleep(40)
    end
    SleepStuds(Pattern.Width / 4)
end

KeyPress(Key.Shift, 25)
Status("pepper complete")
