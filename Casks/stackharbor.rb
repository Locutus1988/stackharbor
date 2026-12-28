cask "stackharbor" do
  version "1.7.0"
  sha256 "a9410bfc7bf940a23144eaf8e766ea8e71220843999bc634615cd4cfe8203d21"

  url "https://github.com/Locutus1988/stackharbor/releases/download/v#{version}/Stackharbor_#{version}_aarch64.dmg"
  name "Stackharbor"
  desc "Docker-Verwaltung in der macOS-Menüleiste"
  homepage "https://github.com/Locutus1988/stackharbor"

  depends_on arch: :arm64

  app "Stackharbor.app"


  zap trash: [
    "~/Library/Application Support/Stackharbor",
    "~/Library/Logs/Stackharbor",
  ]
end
