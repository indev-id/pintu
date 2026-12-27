USE shop;
CREATE TABLE stock (item VARCHAR(80) PRIMARY KEY, shelf VARCHAR(10) NOT NULL, pieces INT NOT NULL);
INSERT INTO stock VALUES ('Coffee beans', 'A1', 40), ('Grinder', 'B3', 7), ('Kettle', 'B4', 12);

-- What docs/agent.md asks for, and no more.
CREATE USER pintu_admin IDENTIFIED BY 'demo-pintu';
GRANT CREATE USER, PROCESS ON *.* TO pintu_admin;
GRANT SELECT ON mysql.user TO pintu_admin;
GRANT ALL ON shop.* TO pintu_admin WITH GRANT OPTION;
GRANT CONNECTION ADMIN ON *.* TO pintu_admin;
