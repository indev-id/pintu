USE billing;
CREATE TABLE invoices (id INT PRIMARY KEY, customer VARCHAR(80) NOT NULL, amount DECIMAL(12, 2) NOT NULL, paid BOOLEAN NOT NULL);
INSERT INTO invoices VALUES (9001, 'Sari', 185000, TRUE), (9002, 'Agus', 1250000, TRUE), (9003, 'Maya', 450000, FALSE);

-- What docs/agent.md asks for, and no more.
CREATE USER pintu_admin IDENTIFIED BY 'demo-pintu';
GRANT CREATE USER, PROCESS ON *.* TO pintu_admin;
GRANT SELECT ON mysql.user TO pintu_admin;
GRANT ALL ON billing.* TO pintu_admin WITH GRANT OPTION;
GRANT CONNECTION_ADMIN ON *.* TO pintu_admin;
